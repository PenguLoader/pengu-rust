//! `https://plugins/`: the plugins folder, served to the client's pages.
//!
//! A URL names a file under the folder, and a script's import of a
//! stylesheet, JSON or a media file gets a small module in its place
//! ([`lookup::shim`]). Each request gets its own handler, which settles the
//! whole answer in `open` and serves it from there.

mod lookup;
mod range;

use std::ffi::{OsStr, c_int, c_void};
use std::fs::File;
use std::io;
use std::ops::Range;
use std::os::windows::fs::FileExt;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use pengu_cef::{CefString, Ref, UserFreeString, call, cef_str, implement};
use pengu_cef_sys::{
    _cef_browser_t, _cef_callback_t, _cef_frame_t, _cef_request_context_t, _cef_request_t,
    _cef_resource_handler_t, _cef_resource_read_callback_t, _cef_resource_skip_callback_t,
    _cef_response_t, _cef_scheme_handler_factory_t, ERR_FAILED, ERR_FILE_NOT_FOUND, ERR_NONE,
    RT_SCRIPT, cef_string_t, int64,
};
use pengu_common::{log_debug, log_error, log_warn};

use crate::config;

/// Serve `https://plugins/` in `context`.
pub(super) fn register(context: &Ref<_cef_request_context_t>) {
    let factory = Factory.into_cef();
    // SAFETY: a live context, given strings it copies and the factory's one
    // reference, which it keeps.
    let registered = unsafe {
        call!(context.register_scheme_handler_factory(
            cef_str!("https"),
            cef_str!("plugins"),
            factory.into_raw()
        ))
    };
    if registered == 0 {
        log_error!("assets: https://plugins/ is not served, the request context refused it");
    }
}

/// Makes a handler for each request.
struct Factory;

implement! {
    impl _cef_scheme_handler_factory_t for Factory {
        fn create(
            &self,
            browser: *mut _cef_browser_t,
            frame: *mut _cef_frame_t,
            _scheme_name: *const cef_string_t,
            request: *mut _cef_request_t,
        ) -> *mut _cef_resource_handler_t {
            // SAFETY: CEF hands over a reference to each, or null. The
            // handler reads the request when CEF opens it.
            drop(unsafe { (Ref::from_raw(browser), Ref::from_raw(frame), Ref::from_raw(request)) });
            Handler::default().into_cef().into_raw()
        }
    }
}

/// One request's handler.
#[derive(Default)]
struct Handler {
    /// What `open` found: `None` before it, and for a file not served.
    found: Mutex<Option<Found>>,
}

impl Handler {
    fn found(&self) -> MutexGuard<'_, Option<Found>> {
        // A panic while it was held leaves the answer whole.
        self.found.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

implement! {
    impl _cef_resource_handler_t for Handler {
        fn open(
            &self,
            request: *mut _cef_request_t,
            handle_request: *mut c_int,
            callback: *mut _cef_callback_t,
        ) -> c_int {
            // SAFETY: CEF hands over a reference to each. The request is
            // answered at once, so the callback goes unused.
            let (request, callback) = unsafe { (Ref::from_raw(request), Ref::from_raw(callback)) };
            drop(callback);
            let found = request.as_ref().and_then(find);
            *self.found() = found;
            // SAFETY: CEF passes where to write whether the request is handled.
            if let Some(handle_request) = unsafe { handle_request.as_mut() } {
                *handle_request = 1;
            }
            1
        }

        fn get_response_headers(
            &self,
            response: *mut _cef_response_t,
            response_length: *mut int64,
            _redirect_url: *mut cef_string_t,
        ) {
            // SAFETY: CEF hands over a reference to the response.
            let Some(response) = (unsafe { Ref::from_raw(response) }) else {
                return;
            };
            // Copied out, so that no lock is held across the calls into CEF.
            let headers = self.found().as_ref().map(|found| found.headers.clone());
            let length = respond(&response, headers);
            // SAFETY: CEF passes where to write the body's length.
            if let Some(response_length) = unsafe { response_length.as_mut() } {
                *response_length = length;
            }
        }

        fn skip(
            &self,
            bytes_to_skip: int64,
            bytes_skipped: *mut int64,
            callback: *mut _cef_resource_skip_callback_t,
        ) -> c_int {
            // SAFETY: CEF hands over a reference to the callback, which an
            // answer given at once does not need.
            drop(unsafe { Ref::from_raw(callback) });
            // CEF reads the Range header too, and skips to the start of its
            // range before it asks for the headers. `open` already set the
            // body to the range the same header names, so the skip is
            // acknowledged in full and moves nothing: fewer bytes would fail
            // the request where it should answer 416.
            let skipped = bytes_to_skip.max(0);
            // SAFETY: CEF passes where to write the count.
            if let Some(bytes_skipped) = unsafe { bytes_skipped.as_mut() } {
                *bytes_skipped = skipped;
            }
            c_int::from(skipped > 0)
        }

        fn read(
            &self,
            data_out: *mut c_void,
            bytes_to_read: c_int,
            bytes_read: *mut c_int,
            callback: *mut _cef_resource_read_callback_t,
        ) -> c_int {
            // SAFETY: as in `skip`.
            drop(unsafe { Ref::from_raw(callback) });
            // SAFETY: CEF passes where to write the count.
            let Some(bytes_read) = (unsafe { bytes_read.as_mut() }) else {
                return 0;
            };
            // The response is complete, unless something is read below.
            *bytes_read = 0;
            let wanted = usize::try_from(bytes_to_read).unwrap_or(0);
            if data_out.is_null() || wanted == 0 {
                return 0;
            }
            // SAFETY: CEF passes a buffer of `bytes_to_read` bytes, this
            // call's alone.
            let buffer = unsafe { std::slice::from_raw_parts_mut(data_out.cast::<u8>(), wanted) };
            let mut found = self.found();
            let Some(found) = found.as_mut() else {
                return 0;
            };
            match found.read(buffer) {
                Ok(count) => {
                    // No more than `bytes_to_read`, so it fits.
                    *bytes_read = c_int::try_from(count).unwrap_or(0);
                    c_int::from(count > 0)
                }
                Err(error) => {
                    let file = found.path.display();
                    log_error!("assets: a read failed, file={file}, error={error}");
                    *bytes_read = ERR_FAILED.0;
                    0
                }
            }
        }
    }
}

/// A file found for a request, and what is served of it.
struct Found {
    path: PathBuf,
    headers: Headers,
    body: Body,
    /// What is left to serve of the body.
    rest: Range<u64>,
}

/// What is served: the file, or a module in its place.
enum Body {
    File(File),
    Module(&'static str),
}

/// A served response's status and the headers particular to it.
#[derive(Clone)]
struct Headers {
    status: c_int,
    /// Empty where libcef knows no type for the extension.
    mime: String,
    /// The ETag of what may be cached, `None` for a script.
    etag: Option<String>,
    content_length: u64,
    content_range: Option<String>,
}

/// The file `request` names, opened, and what is served of it. `None` for a
/// path out of the plugins folder, or a file that is not there.
fn find(request: &Ref<_cef_request_t>) -> Option<Found> {
    // SAFETY: a live request; each string comes back owned.
    let (url, range_header, resource_type) = unsafe {
        (
            UserFreeString::from_raw(call!(request.get_url())),
            UserFreeString::from_raw(call!(request.get_header_by_name(cef_str!("Range")))),
            call!(request.get_resource_type()),
        )
    };
    let url = url.as_str().to_string_lossy();
    let (path, query) = lookup::split(&url)?;
    let plugins = &config::config().plugins_dir;
    let Some((file, javascript)) = lookup::resolve(plugins, &path, &lookup::Disk) else {
        log_warn!(
            "assets: a path that leaves the plugins folder or names a device is refused, path={path}"
        );
        return None;
    };
    let opened = File::open(&file).and_then(|handle| Ok((handle.metadata()?, handle)));
    let (length, handle) = match opened {
        Ok((metadata, handle)) if metadata.is_file() => (metadata.len(), handle),
        _ => {
            log_debug!("assets: not found, path={path}");
            return None;
        }
    };

    let module = if resource_type == RT_SCRIPT {
        lookup::shim(query, &file)
    } else {
        None
    };
    let (body, total, javascript) = match module {
        Some(module) => (Body::Module(module), module.len() as u64, true),
        None => (Body::File(handle), length, javascript),
    };
    let mime = if javascript {
        "text/javascript".to_owned()
    } else {
        file.extension().map(mime_type).unwrap_or_default()
    };
    // A script is fetched anew each time, so that a plugin's edits show on
    // the next load.
    let etag = (mime != "text/javascript")
        .then(|| format!("\"{:08x}\"", lookup::fnv32_1a(url.as_bytes())));
    let range_header = range_header.as_str();
    let range_header = (!range_header.is_empty()).then(|| range_header.to_string_lossy());
    let answer = range::answer(range_header.as_deref(), total);

    Some(Found {
        path: file,
        headers: Headers {
            status: answer.status,
            mime,
            etag,
            content_length: answer.body.end - answer.body.start,
            content_range: answer.content_range,
        },
        body,
        rest: answer.body,
    })
}

impl Found {
    /// Serve the body's next bytes into `buffer`: how many, 0 at its end.
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let left = self.rest.end.saturating_sub(self.rest.start);
        let take = usize::try_from(left).map_or(buffer.len(), |left| left.min(buffer.len()));
        let Some(buffer) = buffer.get_mut(..take) else {
            return Ok(0);
        };
        let count = match &self.body {
            // Short only where the file shrank since `open`: its end.
            Body::File(file) => file.seek_read(buffer, self.rest.start)?,
            Body::Module(text) => {
                let start = usize::try_from(self.rest.start).unwrap_or(usize::MAX);
                let source = text.as_bytes().get(start..).unwrap_or_default();
                let count = source.len().min(buffer.len());
                if let (Some(to), Some(from)) = (buffer.get_mut(..count), source.get(..count)) {
                    to.copy_from_slice(from);
                }
                count
            }
        };
        self.rest.start += count as u64;
        Ok(count)
    }
}

/// Fill `response` from `headers`, `None` for a file not served. The
/// body's length, -1 where there is none: CEF writes `Content-Length` from
/// it, unless the request's range has an end, which CEF counts from itself.
fn respond(response: &Ref<_cef_response_t>, headers: Option<Headers>) -> int64 {
    set_header(response, "Access-Control-Allow-Origin", "*");
    let Some(headers) = headers else {
        // SAFETY: a live response.
        unsafe {
            call!(response.set_status(404));
            call!(response.set_error(ERR_FILE_NOT_FOUND));
        }
        return -1;
    };
    // SAFETY: a live response.
    unsafe {
        call!(response.set_status(headers.status));
        call!(response.set_error(ERR_NONE));
    }
    if !headers.mime.is_empty() {
        let mime = CefString::new(&headers.mime);
        // SAFETY: a live response, given a string it copies.
        unsafe { call!(response.set_mime_type(mime.as_raw())) };
    }
    match &headers.etag {
        Some(etag) => {
            set_header(response, "Cache-Control", "max-age=31536000, immutable");
            set_header(response, "ETag", etag);
        }
        None => set_header(response, "Cache-Control", "no-store"),
    }
    // On every response: a media element learns from a 200 that it may seek.
    set_header(response, "Accept-Ranges", "bytes");
    if let Some(content_range) = &headers.content_range {
        set_header(response, "Content-Range", content_range);
    }
    int64::try_from(headers.content_length).unwrap_or(-1)
}

fn set_header(response: &Ref<_cef_response_t>, name: &str, value: &str) {
    let (name, value) = (CefString::new(name), CefString::new(value));
    // SAFETY: a live response, given strings it copies.
    unsafe { call!(response.set_header_by_name(name.as_raw(), value.as_raw(), 1)) };
}

/// The MIME type libcef gives a file's extension, empty for one it does not
/// know.
fn mime_type(extension: &OsStr) -> String {
    let Some(get) =
        pengu_cef_sys::libcef().and_then(|libcef| libcef.cef_get_mime_type.as_ref().ok())
    else {
        return String::new();
    };
    let extension = CefString::new(&extension.to_string_lossy());
    // SAFETY: libcef's function, given a string it only reads; the type
    // comes back owned.
    let mime = unsafe { UserFreeString::from_raw(get(extension.as_raw())) };
    mime.as_str().to_string_lossy()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn module(text: &'static str, rest: Range<u64>) -> Found {
        Found {
            path: PathBuf::new(),
            headers: Headers {
                status: 200,
                mime: String::new(),
                etag: None,
                content_length: 0,
                content_range: None,
            },
            body: Body::Module(text),
            rest,
        }
    }

    fn read_all(found: &mut Found, chunk: usize) -> Vec<u8> {
        let mut served = Vec::new();
        loop {
            let mut buffer = vec![0; chunk];
            let count = found.read(&mut buffer).unwrap();
            if count == 0 {
                return served;
            }
            served.extend_from_slice(&buffer[..count]);
        }
    }

    #[test]
    fn a_body_is_served_in_chunks_up_to_its_range() {
        assert_eq!(read_all(&mut module("abcdefg", 0..7), 3), b"abcdefg");
        assert_eq!(read_all(&mut module("abcdefg", 2..5), 2), b"cde");
        assert_eq!(read_all(&mut module("abcdefg", 0..0), 4), b"");
        // A range past the end serves what there is.
        assert_eq!(read_all(&mut module("abc", 1..10), 4), b"bc");
    }

    #[test]
    fn a_file_is_served_from_its_range() {
        let path = std::env::temp_dir().join(format!("pengu-assets-{}.bin", std::process::id()));
        std::fs::write(&path, b"0123456789").unwrap();
        let mut found = module("", 3..8);
        found.body = Body::File(File::open(&path).unwrap());
        let served = read_all(&mut found, 2);
        drop(found);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(served, b"34567");
    }
}
