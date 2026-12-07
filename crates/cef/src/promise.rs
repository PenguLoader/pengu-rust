//! Promises settled by work done off the renderer thread.
//!
//! A native that would hold the page up on a file returns a promise
//! instead. The promise and its context stay on the renderer thread, in a
//! table of those pending, and the work is given the promise's number. Its
//! outcome is plain data, which a task posted back to the renderer thread
//! makes into V8 values and settles the promise with. So no V8 value is ever
//! touched, or released, off its thread.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::mem::ManuallyDrop;
use std::sync::{Condvar, Mutex, OnceLock, PoisonError};
use std::thread;

use pengu_cef_sys::{_cef_task_t, TID_RENDERER, V8_PROPERTY_ATTRIBUTE_READONLY};
use pengu_common::{guard, log_debug, log_error, log_warn};

use crate::v8::{self, Context, Value};
use crate::{CefString, implement};

/// What a promise is resolved with: plain data, made into V8 values on the
/// renderer thread.
#[derive(Debug, Clone, PartialEq)]
pub enum Data {
    Undefined,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Data>),
    /// An object of read-only properties, in order.
    Object(Vec<(&'static str, Data)>),
}

/// How a promise is settled: resolved with data, or rejected with an
/// `Error` whose message this is.
pub type Outcome = Result<Data, String>;

/// A promise left pending, to be settled from any thread. Dropped unsettled,
/// it rejects the promise, so that none waits forever.
#[derive(Debug)]
pub struct Pending {
    id: u64,
    /// The native the promise came from, which a rejection names.
    name: &'static str,
    settled: bool,
}

impl Pending {
    /// Settle the promise with `outcome`, on the renderer thread.
    pub fn settle(mut self, outcome: Outcome) {
        self.settled = true;
        post(self.id, self.name, outcome);
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        if !self.settled {
            post(self.id, self.name, Err(failed(self.name)));
        }
    }
}

/// A new promise, in the context running on this thread, and its pending
/// side. On the renderer thread, in a call from V8, as the natives are;
/// `None` elsewhere, or without libcef.
pub fn pending(name: &'static str) -> Option<(Value, Pending)> {
    if !on_renderer_thread() {
        return None;
    }
    let context = v8::current_context()?;
    // Kept past the call, the context is entered to make values in it, as V8
    // asks. The C++ core found that skipping this crashed the renderer early.
    let promise = v8::within(&context, v8::promise).flatten()?;
    let id = NEXT.with(|next| {
        let id = next.get();
        next.set(id.wrapping_add(1));
        id
    });
    let entry = Entry {
        context,
        promise: promise.clone(),
    };
    PENDING.with_borrow_mut(|pending| pending.insert(id, ManuallyDrop::new(entry)));
    let pending = Pending {
        id,
        name,
        settled: false,
    };
    Some((promise, pending))
}

/// A promise for `work`'s outcome: `work` runs on the pool, and the promise
/// is settled on the renderer thread. A panic in `work` rejects it. `None`
/// where [`pending`] makes no promise, and `work` does not run.
pub fn spawn(name: &'static str, work: impl FnOnce() -> Outcome + Send + 'static) -> Option<Value> {
    let (promise, pending) = pending(name)?;
    submit(Box::new(move || {
        let entry = format!("promise: {name}");
        let outcome = guard(&entry, || Err(failed(name)), work);
        pending.settle(outcome);
    }));
    Some(promise)
}

/// The message of a promise whose work failed, as a native's exception says.
fn failed(name: &str) -> String {
    format!("{name} failed")
}

fn on_renderer_thread() -> bool {
    let currently_on = pengu_cef_sys::libcef()
        .and_then(|libcef| libcef.cef_currently_on.as_ref().ok())
        .copied();
    // SAFETY: libcef's function, which only compares threads.
    currently_on.is_some_and(|currently_on| unsafe { currently_on(TID_RENDERER) } != 0)
}

/// A promise pending, with the context it is settled in.
struct Entry {
    context: Context,
    promise: Value,
}

thread_local! {
    /// The promises pending on this thread, the renderer's, by number. Never
    /// dropped: the thread ends with the process, when CEF may be gone.
    static PENDING: RefCell<BTreeMap<u64, ManuallyDrop<Entry>>> =
        const { RefCell::new(BTreeMap::new()) };
    static NEXT: Cell<u64> = const { Cell::new(0) };
}

/// Carry `outcome` to the renderer thread, where the promise `id` is
/// settled.
fn post(id: u64, name: &'static str, outcome: Outcome) {
    let Some(post_task) = pengu_cef_sys::libcef()
        .and_then(|libcef| libcef.cef_post_task.as_ref().ok())
        .copied()
    else {
        return;
    };
    let task = Settle {
        id,
        name,
        outcome: Mutex::new(Some(outcome)),
    }
    .into_cef();
    // SAFETY: libcef's function, given the task's reference, which it takes
    // whether or not the task is posted.
    if unsafe { post_task(TID_RENDERER, task.into_raw()) } == 0 {
        log_warn!("promise: a promise is not settled, the renderer thread is gone, name={name}");
    }
}

/// The task that settles a promise, on the renderer thread.
struct Settle {
    id: u64,
    name: &'static str,
    /// Taken when the task runs, once.
    outcome: Mutex<Option<Outcome>>,
}

implement! {
    impl _cef_task_t for Settle {
        fn execute(&self) {
            let outcome = self
                .outcome
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            // Out of the table before V8 runs: settling runs the page's
            // reactions, which may make promises of their own.
            let entry = PENDING.with_borrow_mut(|pending| pending.remove(&self.id));
            if let (Some(outcome), Some(entry)) = (outcome, entry) {
                settle(&ManuallyDrop::into_inner(entry), self.name, outcome);
            }
        }
    }
}

fn settle(entry: &Entry, name: &str, outcome: Outcome) {
    let settled = v8::within(&entry.context, || match outcome {
        Ok(data) => match make(data) {
            Some(value) => v8::resolve(&entry.promise, Some(value)),
            None => v8::reject(&entry.promise, &failed(name)),
        },
        Err(message) => v8::reject(&entry.promise, &message),
    });
    match settled {
        Some(true) => {}
        Some(false) => log_error!("promise: a promise is not settled, name={name}"),
        // Not a failure: the page navigated, and its promises went with it.
        None => log_debug!("promise: a promise is not settled, its page is gone, name={name}"),
    }
}

/// `data` as V8 values, in the context entered.
fn make(data: Data) -> Option<Value> {
    match data {
        Data::Undefined => v8::undefined(),
        Data::Bool(value) => v8::boolean(value),
        Data::Number(value) => v8::number(value),
        Data::String(value) => v8::string(&CefString::new(&value)),
        Data::Array(values) => v8::array(values.into_iter().map(make).collect::<Option<_>>()?),
        Data::Object(fields) => {
            let object = v8::object()?;
            for (key, value) in fields {
                if !v8::set(&object, key, make(value)?, V8_PROPERTY_ATTRIBUTE_READONLY) {
                    return None;
                }
            }
            Some(object)
        }
    }
}

/// What the pool runs.
type Job = Box<dyn FnOnce() + Send>;

/// Three workers, as the C++ core had: enough for a load, a flush and a
/// write at once, without a thread for each call.
const WORKERS: usize = 3;

static JOBS: Mutex<VecDeque<Job>> = Mutex::new(VecDeque::new());
static QUEUED: Condvar = Condvar::new();

/// Run `job` on the pool, whose workers start with the first job.
fn submit(job: Job) {
    static STARTED: OnceLock<usize> = OnceLock::new();
    if *STARTED.get_or_init(start) == 0 {
        // No worker could start: the job runs here, holding the page up.
        guard("promise: a job", || (), job);
        return;
    }
    JOBS.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push_back(job);
    QUEUED.notify_one();
}

/// Start the workers. How many started.
fn start() -> usize {
    (0..WORKERS)
        .filter(|index| {
            thread::Builder::new()
                .name(format!("pengu-pool-{index}"))
                .spawn(work)
                .inspect_err(|error| log_error!("promise: a worker is not started, error={error}"))
                .is_ok()
        })
        .count()
}

/// A worker: each job in turn, for as long as the process runs. A job that
/// panics leaves the worker running.
fn work() {
    loop {
        let job = {
            let mut jobs = JOBS.lock().unwrap_or_else(PoisonError::into_inner);
            loop {
                if let Some(job) = jobs.pop_front() {
                    break job;
                }
                jobs = QUEUED.wait(jobs).unwrap_or_else(PoisonError::into_inner);
            }
        };
        guard("promise: a job", || (), job);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    #[test]
    fn jobs_run_on_the_pool_and_those_that_panic_do_not_stop_it() {
        let (sender, received) = mpsc::channel();
        // As many as there are workers, so that one that ended its worker
        // would leave the pool with none.
        for _ in 0..WORKERS {
            submit(Box::new(|| panic!("on purpose, in a job")));
        }
        for index in 0..WORKERS * 4 {
            let sender = sender.clone();
            submit(Box::new(move || {
                let name = thread::current().name().map(str::to_owned);
                sender.send((index, name)).unwrap();
            }));
        }
        let mut ran: Vec<_> = (0..WORKERS * 4)
            .map(|_| received.recv_timeout(Duration::from_secs(5)).unwrap())
            .collect();
        ran.sort();
        for (expected, (index, name)) in ran.into_iter().enumerate() {
            assert_eq!(index, expected);
            assert!(name.unwrap().starts_with("pengu-pool-"));
        }
    }

    /// A test process has no libcef: no promise is made, and no work runs.
    #[test]
    fn without_libcef_no_promise_is_made_and_the_work_does_not_run() {
        let ran = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&ran);
        let promise = spawn("Test", move || {
            flag.store(true, Ordering::SeqCst);
            Ok(Data::Undefined)
        });
        assert!(promise.is_none());
        assert!(pending("Test").is_none());
        thread::sleep(Duration::from_millis(50));
        assert!(!ran.load(Ordering::SeqCst));
    }
}
