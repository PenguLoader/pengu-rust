//! Stopping a panic where C calls in.
//!
//! The core runs inside a client it does not own. A panic that unwound into
//! the C that called it would abort that client, so every entry from C runs
//! its body through `guard`: the panic is logged, and the entry returns a
//! fallback instead. A hook's fallback calls the original; a callback's
//! returns its default.

use std::any::Any;
use std::panic::{self, AssertUnwindSafe};

/// Run `body`. If it panics, log the panic under `entry` and return
/// `fallback()` instead.
///
/// `fallback` runs outside the catch, so it must not panic itself.
///
/// Unwind safety is asserted, not proven. State an entry shares beyond its
/// own call has to stay usable after a panic part-way through it, as a
/// `OnceLock` or a `Mutex` does.
pub fn guard<T>(entry: &str, fallback: impl FnOnce() -> T, body: impl FnOnce() -> T) -> T {
    match panic::catch_unwind(AssertUnwindSafe(body)) {
        Ok(value) => value,
        Err(payload) => {
            crate::log_error!("{entry}: panicked, {}", message(&*payload));
            fallback()
        }
    }
}

/// The panic's message, when it carried one.
fn message(payload: &(dyn Any + Send)) -> &str {
    if let Some(text) = payload.downcast_ref::<&str>() {
        text
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text
    } else {
        "with a payload that is not a string"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log::{self, Level};
    use std::sync::Mutex;

    static LINES: Mutex<Vec<String>> = Mutex::new(Vec::new());

    fn capture(_: Level, line: &str) {
        LINES.lock().unwrap().push(line.to_owned());
    }

    #[test]
    fn a_panic_comes_back_as_the_fallback_and_is_logged() {
        assert!(log::set_sink(capture), "only this test sets the sink");

        let value = guard("test-entry", || 7, || -> i32 { panic!("on purpose") });

        assert_eq!(value, 7);
        let lines = LINES.lock().unwrap();
        assert!(
            lines
                .iter()
                .any(|line| line.contains("test-entry") && line.contains("on purpose")),
            "{lines:?}"
        );
    }

    #[test]
    fn a_body_that_returns_skips_the_fallback() {
        let value = guard("test-entry", || unreachable!("the fallback ran"), || 3);
        assert_eq!(value, 3);
    }
}
