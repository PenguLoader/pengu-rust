//! The DataStore file: one JSON object, in which plugins keep their
//! settings, at `<data root>\datastore`.
//!
//! Its bytes are the JSON's XORed with a fixed key, as the C++ core wrote
//! them, so a v1.1.6 datastore reads as it did. That keeps the text from a
//! casual look and protects nothing.
//!
//! The page never waits on the file. A load runs on the promise pool. A save
//! goes to the writer, a thread that writes the latest JSON it was given, so
//! a burst of saves writes once. A flush is answered when the writer has
//! nothing left to write.

use std::fs;
use std::io;
use std::mem;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;

use pengu_cef::promise::{Data, Pending};
use pengu_common::{guard, log_debug, log_error};

use crate::config;

/// The key, cycled over the file's bytes.
const KEY: &[u8] = b"A5dgY6lz9fpG9kGNiH1mZ";

/// What the page is told of a file that is not written.
const NOT_WRITTEN: &str = "the datastore is not written";

/// XOR `data` with the key: the file's bytes from the JSON's, and back.
fn transform(data: &mut [u8]) {
    for (byte, key) in data.iter_mut().zip(KEY.iter().cycle()) {
        *byte ^= key;
    }
}

/// The JSON in the file at `path`, `{}` where there is no file. An error,
/// for the page, where it cannot be read.
pub(super) fn load(path: &Path) -> Result<String, String> {
    if !path.is_file() {
        return Ok("{}".to_owned());
    }
    match fs::read(path) {
        Ok(mut data) => {
            transform(&mut data);
            Ok(String::from_utf8_lossy(&data).into_owned())
        }
        Err(error) => {
            log_error!(
                "datastore: not read, file={}, error={error}",
                path.display()
            );
            Err("the datastore is not read".to_owned())
        }
    }
}

/// Replace the file at `path` with `json`. Written beside it first, then
/// moved over it, so a client killed during the write leaves the old file
/// whole, and a load never reads half of one.
fn save(path: &Path, json: &str) -> io::Result<()> {
    let mut data = json.as_bytes().to_vec();
    transform(&mut data);
    let staged = path.with_extension("tmp");
    fs::write(&staged, &data)?;
    fs::rename(&staged, path).inspect_err(|_| {
        // Nothing to do if this fails too: the next save writes it again.
        let _ = fs::remove_file(&staged);
    })
}

/// The writer of the data root's datastore, started with the first save or
/// flush.
pub(super) fn writer() -> &'static Writer<Pending> {
    static WRITER: OnceLock<Arc<Writer<Pending>>> = OnceLock::new();
    WRITER.get_or_init(|| {
        let path = config::datastore_path();
        Writer::start(move |json| {
            let saved = save(&path, json);
            if saved.is_ok() {
                log_debug!("datastore: written, bytes={}", json.len());
            }
            saved.map_err(|error| {
                log_error!(
                    "datastore: not written, file={}, error={error}",
                    path.display()
                );
                NOT_WRITTEN.to_owned()
            })
        })
    })
}

/// Told when the writer has nothing left to write: `Ok` where the file holds
/// the latest JSON, else why it does not.
pub(super) trait Waiter: Send + 'static {
    fn done(self, written: Result<(), String>);
}

impl Waiter for Pending {
    fn done(self, written: Result<(), String>) {
        self.settle(written.map(|()| Data::Undefined));
    }
}

/// How the writer writes a JSON, an error being the page's message.
type Write = Box<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

/// Writes the latest JSON it is given on a thread of its own, and tells
/// those who flush when it has nothing left to write.
pub(super) struct Writer<W> {
    state: Mutex<State<W>>,
    /// Signalled when there is JSON to write.
    queued: Condvar,
    write: Write,
}

struct State<W> {
    /// The latest JSON given, not yet being written.
    next: Option<String>,
    writing: bool,
    /// The last write's outcome: whether the file holds the latest JSON.
    written: Result<(), String>,
    /// The flushes waiting for the writer to have nothing left to write.
    waiters: Vec<W>,
    /// Whether its thread runs. Where it could not start, each save is
    /// written at once.
    running: bool,
}

impl<W: Waiter> Writer<W> {
    /// A writer that writes with `write`, its thread started.
    fn start(write: impl Fn(&str) -> Result<(), String> + Send + Sync + 'static) -> Arc<Self> {
        let writer = Arc::new(Self {
            state: Mutex::new(State {
                next: None,
                writing: false,
                written: Ok(()),
                waiters: Vec::new(),
                running: false,
            }),
            queued: Condvar::new(),
            write: Box::new(write),
        });
        let running = Arc::clone(&writer);
        let started = thread::Builder::new()
            .name("pengu-datastore".to_owned())
            .spawn(move || running.run());
        match started {
            Ok(_) => writer.lock().running = true,
            Err(error) => log_error!(
                "datastore: the writer is not started, saves hold the page up, error={error}"
            ),
        }
        writer
    }

    /// Have the file hold `json`, after any write under way. A save given
    /// before that write ends is replaced by this one.
    pub(super) fn save(&self, json: String) {
        let mut state = self.lock();
        if !state.running {
            drop(state);
            let written = self.write_now(&json);
            self.lock().written = written;
            return;
        }
        state.next = Some(json);
        drop(state);
        self.queued.notify_one();
    }

    /// Tell `waiter` when the writer has nothing left to write: at once
    /// where it has nothing now.
    pub(super) fn flush(&self, waiter: W) {
        let mut state = self.lock();
        if state.next.is_some() || state.writing {
            state.waiters.push(waiter);
            return;
        }
        let written = state.written.clone();
        // Told outside the lock: telling posts to CEF.
        drop(state);
        waiter.done(written);
    }

    fn run(&self) {
        loop {
            let json = {
                let mut state = self.lock();
                loop {
                    if let Some(json) = state.next.take() {
                        state.writing = true;
                        break json;
                    }
                    state = self
                        .queued
                        .wait(state)
                        .unwrap_or_else(PoisonError::into_inner);
                }
            };
            let written = self.write_now(&json);
            let waiters = {
                let mut state = self.lock();
                state.writing = false;
                state.written.clone_from(&written);
                // Those waiting wait on for a save given during the write.
                if state.next.is_some() {
                    Vec::new()
                } else {
                    mem::take(&mut state.waiters)
                }
            };
            for waiter in waiters {
                waiter.done(written.clone());
            }
        }
    }

    /// Write `json`. A panic in the write fails it, and leaves the writer
    /// running.
    fn write_now(&self, json: &str) -> Result<(), String> {
        guard(
            "datastore: a write",
            || Err(NOT_WRITTEN.to_owned()),
            || (self.write)(json),
        )
    }

    fn lock(&self) -> MutexGuard<'_, State<W>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl<W> std::fmt::Debug for Writer<W> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Writer").finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use std::fs::OpenOptions;
    use std::os::windows::fs::OpenOptionsExt;
    use std::path::PathBuf;
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::time::Duration;

    use super::*;

    const WAIT: Duration = Duration::from_secs(5);

    /// A folder of its own for each test, removed when it ends.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("pengu-datastore-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    type Answer = Result<(), String>;

    impl Waiter for Sender<Answer> {
        fn done(self, written: Answer) {
            let _ = self.send(written);
        }
    }

    /// A writer whose writes are held: each JSON it starts to write is sent
    /// to `started`, and the write ends with what `finish` is sent.
    struct Held {
        writer: Arc<Writer<Sender<Answer>>>,
        started: Receiver<String>,
        finish: Sender<Answer>,
    }

    impl Held {
        fn new() -> Self {
            let (starts, started) = mpsc::channel();
            let (finish, finishes) = mpsc::channel();
            let finishes = Mutex::new(finishes);
            let writer = Writer::start(move |json: &str| {
                starts.send(json.to_owned()).unwrap();
                finishes.lock().unwrap().recv_timeout(WAIT).unwrap()
            });
            Self {
                writer,
                started,
                finish,
            }
        }

        fn started(&self) -> String {
            self.started.recv_timeout(WAIT).unwrap()
        }

        fn flush(&self) -> Receiver<Answer> {
            let (done, answered) = mpsc::channel();
            self.writer.flush(done);
            answered
        }
    }

    #[test]
    fn the_key_cycles_over_the_bytes() {
        let mut zeros = [0u8; 22];
        transform(&mut zeros);
        assert_eq!(&zeros[..21], KEY);
        assert_eq!(zeros[21], b'A');
    }

    #[test]
    fn a_missing_file_is_an_empty_object() {
        let folder = Folder::new("missing");
        assert_eq!(load(&folder.0.join("datastore")), Ok("{}".to_owned()));
    }

    #[test]
    fn a_file_that_cannot_be_read_is_an_error_not_an_empty_object() {
        let folder = Folder::new("locked");
        let path = folder.0.join("datastore");
        save(&path, r#"{"a":1}"#).unwrap();
        let _locked = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        assert!(load(&path).is_err());
    }

    #[test]
    fn the_file_holds_the_json_xored_with_the_key() {
        let folder = Folder::new("bytes");
        let path = folder.0.join("datastore");
        save(&path, "{}").unwrap();
        // '{' ^ 'A' and '}' ^ '5', as the C++ core wrote them.
        assert_eq!(fs::read(&path).unwrap(), b":H");
        assert_eq!(load(&path), Ok("{}".to_owned()));
    }

    #[test]
    fn a_save_replaces_the_whole_file_and_leaves_nothing_beside_it() {
        let folder = Folder::new("replace");
        let path = folder.0.join("datastore");
        let long = r##"{"theme":{"accent":"#ff0000","blur":true},"plugins":["a","b","c"]}"##;
        save(&path, long).unwrap();
        assert_eq!(load(&path), Ok(long.to_owned()));
        save(&path, r#"{"a":1}"#).unwrap();
        assert_eq!(load(&path), Ok(r#"{"a":1}"#.to_owned()));
        let names: Vec<_> = fs::read_dir(&folder.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, ["datastore"]);
    }

    #[test]
    fn saves_given_during_a_write_write_once_the_latest() {
        let held = Held::new();
        held.writer.save("1".to_owned());
        assert_eq!(held.started(), "1");
        held.writer.save("2".to_owned());
        held.writer.save("3".to_owned());
        held.finish.send(Ok(())).unwrap();
        assert_eq!(held.started(), "3");
        held.finish.send(Ok(())).unwrap();
        assert_eq!(held.flush().recv_timeout(WAIT).unwrap(), Ok(()));
        assert!(held.started.try_recv().is_err());
    }

    #[test]
    fn a_flush_is_answered_when_the_write_under_way_ends() {
        let held = Held::new();
        held.writer.save("1".to_owned());
        held.started();
        let answered = held.flush();
        assert!(answered.recv_timeout(Duration::from_millis(100)).is_err());
        held.finish.send(Ok(())).unwrap();
        assert_eq!(answered.recv_timeout(WAIT).unwrap(), Ok(()));
    }

    #[test]
    fn a_flush_waits_for_a_save_given_during_the_write() {
        let held = Held::new();
        held.writer.save("1".to_owned());
        held.started();
        held.writer.save("2".to_owned());
        let answered = held.flush();
        held.finish.send(Ok(())).unwrap();
        assert_eq!(held.started(), "2");
        assert!(answered.try_recv().is_err());
        held.finish.send(Ok(())).unwrap();
        assert_eq!(answered.recv_timeout(WAIT).unwrap(), Ok(()));
    }

    #[test]
    fn a_flush_with_nothing_to_write_is_answered_at_once() {
        let held = Held::new();
        assert_eq!(held.flush().try_recv().unwrap(), Ok(()));
    }

    #[test]
    fn a_failed_write_fails_each_flush_until_a_write_succeeds() {
        let held = Held::new();
        held.writer.save("1".to_owned());
        held.started();
        held.finish.send(Err("full".to_owned())).unwrap();
        assert_eq!(
            held.flush().recv_timeout(WAIT).unwrap(),
            Err("full".to_owned())
        );
        assert_eq!(
            held.flush().recv_timeout(WAIT).unwrap(),
            Err("full".to_owned())
        );
        held.writer.save("2".to_owned());
        held.started();
        held.finish.send(Ok(())).unwrap();
        assert_eq!(held.flush().recv_timeout(WAIT).unwrap(), Ok(()));
    }

    #[test]
    fn a_write_that_panics_fails_the_flush_and_the_writer_runs_on() {
        let writer: Arc<Writer<Sender<Answer>>> = Writer::start(|json: &str| {
            assert_ne!(json, "panic", "on purpose, in a write");
            Ok(())
        });
        let flush = || {
            let (done, answered) = mpsc::channel();
            writer.flush(done);
            answered.recv_timeout(WAIT).unwrap()
        };
        writer.save("panic".to_owned());
        assert_eq!(flush(), Err(NOT_WRITTEN.to_owned()));
        writer.save("{}".to_owned());
        assert_eq!(flush(), Ok(()));
    }

    #[test]
    fn the_file_holds_the_latest_save() {
        let folder = Folder::new("writer");
        let path = folder.0.join("datastore");
        let target = path.clone();
        let writer: Arc<Writer<Sender<Answer>>> =
            Writer::start(move |json| save(&target, json).map_err(|error| error.to_string()));
        writer.save(r#"{"a":1}"#.to_owned());
        writer.save(r#"{"a":2}"#.to_owned());
        let (done, answered) = mpsc::channel();
        writer.flush(done);
        assert_eq!(answered.recv_timeout(WAIT).unwrap(), Ok(()));
        assert_eq!(load(&path), Ok(r#"{"a":2}"#.to_owned()));
    }
}
