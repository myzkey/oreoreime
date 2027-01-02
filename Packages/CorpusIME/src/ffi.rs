//! The engine for other languages. `include/oreoreime_core.h` is the contract.
//! Nothing but bytes, numbers and a handle crosses the boundary, and no panic
//! does.
//!
//! A handle is a number, not an address: the engines are kept in a table here,
//! and every call looks its engine up. A handle that was closed, or never
//! opened, is found nowhere and refused, instead of being read as memory that
//! may have been freed. Handles are never given out twice, so an old one cannot
//! reach a newer engine either. A call that found its engine holds it until it
//! returns: closing takes it out of the table and gives up what runs, and the
//! engine is freed when its last call is over.
use crate::{
    options,
    protocol::{respond, Request},
    Engine,
};
use std::{
    collections::BTreeMap,
    panic::{catch_unwind, AssertUnwindSafe},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};

// A panic that aborts would end the host instead of becoming `BROKEN`.
#[cfg(panic = "abort")]
compile_error!("The C ABI needs panics that unwind");

const OK: i32 = 0;
const INVALID: i32 = 1;
const FAILED: i32 = 2;
const BROKEN: i32 = 3;
/// The version of the header that this library follows.
const VERSION: u32 = 2;
/// Bytes of settings or of a request, and of an answer.
const LONGEST_INPUT: usize = 1 << 16;
const LONGEST_OUTPUT: usize = 1 << 26;

/// An engine that may move to another thread. Its dictionary connection is
/// used by one thread at a time, under the lock of `Shared`, and `open` makes
/// sure that SQLite lets a connection do that.
struct Movable(Engine);
// SAFETY: see above; the rest of the engine is owned data and read-only maps.
unsafe impl Send for Movable {}
impl std::ops::Deref for Movable {
    type Target = Engine;
    fn deref(&self) -> &Engine {
        &self.0
    }
}
impl std::ops::DerefMut for Movable {
    fn deref_mut(&mut self) -> &mut Engine {
        &mut self.0
    }
}
struct Shared {
    /// Empty once a panic may have left the engine half changed.
    engine: Mutex<Option<Movable>>,
    /// Outside the lock, so that a request can be given up while it runs.
    given_up: Arc<AtomicU64>,
}
/// The open engines by their handles. It is locked only to find, add or take
/// out one, never while an engine works.
static OPEN: Mutex<BTreeMap<u64, Arc<Shared>>> = Mutex::new(BTreeMap::new());
/// The next handle. 0 is none.
static NEXT: AtomicU64 = AtomicU64::new(1);

fn table() -> std::sync::MutexGuard<'static, BTreeMap<u64, Arc<Shared>>> {
    // Nothing panics while it is held, but a poisoned table is still whole.
    OPEN.lock().unwrap_or_else(|e| e.into_inner())
}
fn find(handle: u64) -> Option<Arc<Shared>> {
    table().get(&handle).cloned()
}

#[repr(C)]
pub struct Text {
    bytes: *mut u8,
    length: usize,
}

unsafe fn input<'a>(bytes: *const u8, length: usize) -> Result<&'a str, String> {
    if bytes.is_null() || length > LONGEST_INPUT {
        return Err("Missing or too long input".into());
    }
    std::str::from_utf8(std::slice::from_raw_parts(bytes, length)).map_err(|e| e.to_string())
}
unsafe fn write(output: *mut Text, text: String) {
    if !output.is_null() {
        let bytes = Box::into_raw(text.into_bytes().into_boxed_slice());
        *output = Text {
            bytes: bytes.cast(),
            length: bytes.len(),
        };
    }
}
/// Runs `work` and reports its text, or what went wrong, in `output`.
unsafe fn guarded(output: *mut Text, work: impl FnOnce() -> Result<String, (i32, String)>) -> i32 {
    let (status, text) = match catch_unwind(AssertUnwindSafe(work)) {
        Ok(Ok(text)) if text.len() <= LONGEST_OUTPUT => (OK, text),
        Ok(Ok(_)) => (FAILED, "Answer too long".into()),
        Ok(Err(error)) => error,
        Err(_) => (BROKEN, "Internal error".into()),
    };
    write(output, text);
    status
}
/// The same for calls that answer with nothing but their status.
fn quiet(work: impl FnOnce() -> i32) -> i32 {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or(BROKEN)
}

#[no_mangle]
pub extern "C" fn oreoreime_core_version() -> u32 {
    VERSION
}
/// # Safety
/// `settings` has `length` readable bytes, or is NULL; `handle` and `error` can
/// be written, or are NULL.
#[no_mangle]
pub unsafe extern "C" fn oreoreime_core_open(
    settings: *const u8,
    length: usize,
    handle: *mut u64,
    error: *mut Text,
) -> i32 {
    if handle.is_null() {
        return INVALID;
    }
    *handle = 0;
    guarded(error, || {
        let args: Vec<String> = input(settings, length)
            .and_then(|text| serde_json::from_str(text).map_err(|e| e.to_string()))
            .map_err(|e| (INVALID, e))?;
        // SAFETY: a call without arguments that only reads how SQLite was built.
        if unsafe { crate::sqlite::sqlite3_threadsafe() } == 0 {
            return Err((FAILED, "SQLite is not built for threads".into()));
        }
        let engine = options::open(&args).map_err(|e| (FAILED, e))?;
        let shared = Arc::new(Shared {
            given_up: engine.given_up.clone(),
            engine: Mutex::new(Some(Movable(engine))),
        });
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        table().insert(number, shared);
        *handle = number;
        Ok(String::new())
    })
}
/// # Safety
/// `request` has `length` readable bytes, or is NULL, and `answer` can be
/// written, or is NULL.
#[no_mangle]
pub unsafe extern "C" fn oreoreime_core_answer(
    handle: u64,
    request: *const u8,
    length: usize,
    answer: *mut Text,
) -> i32 {
    guarded(answer, || {
        let shared = find(handle).ok_or((INVALID, "No engine".into()))?;
        let request: Request = input(request, length)
            .and_then(|text| serde_json::from_str(text).map_err(|e| e.to_string()))
            .map_err(|e| (INVALID, e))?;
        let mut slot = shared.engine.lock().unwrap_or_else(|e| e.into_inner());
        // Put back only if there was no panic.
        let mut engine = slot.take().ok_or((BROKEN, "Engine is broken".into()))?;
        let found = respond(&mut engine, request, true);
        *slot = Some(engine);
        found.map(|v| v.to_string()).map_err(|e| (FAILED, e))
    })
}
#[no_mangle]
pub extern "C" fn oreoreime_core_give_up(handle: u64, request: u64) -> i32 {
    quiet(|| match find(handle) {
        Some(shared) => {
            shared.given_up.fetch_max(request, Ordering::Relaxed);
            OK
        }
        None => INVALID,
    })
}
#[no_mangle]
pub extern "C" fn oreoreime_core_forget(handle: u64) -> i32 {
    quiet(|| {
        let Some(shared) = find(handle) else {
            return INVALID;
        };
        let mut slot = shared.engine.lock().unwrap_or_else(|e| e.into_inner());
        match slot.as_mut() {
            Some(engine) => {
                engine.forget();
                OK
            }
            None => BROKEN,
        }
    })
}
/// # Safety
/// `text` was written by this library and not freed since, or is NULL, or its
/// `bytes` are NULL.
#[no_mangle]
pub unsafe extern "C" fn oreoreime_core_free(text: *mut Text) {
    if let Some(text) = text.as_mut() {
        if !text.bytes.is_null() {
            let bytes = std::ptr::slice_from_raw_parts_mut(text.bytes, text.length);
            let _ = catch_unwind(AssertUnwindSafe(|| drop(Box::from_raw(bytes))));
        }
        text.bytes = std::ptr::null_mut();
        text.length = 0;
    }
}
#[no_mangle]
pub extern "C" fn oreoreime_core_close(handle: u64) -> i32 {
    quiet(|| {
        let Some(shared) = table().remove(&handle) else {
            return INVALID;
        };
        // What runs gives up; the engine goes with the last call that holds it.
        shared.given_up.store(u64::MAX, Ordering::Relaxed);
        drop(shared);
        OK
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{dictionary, weights};
    const EMPTY: Text = Text {
        bytes: std::ptr::null_mut(),
        length: 0,
    };
    fn taken(mut text: Text) -> String {
        let found = if text.length == 0 {
            String::new()
        } else {
            let bytes = unsafe { std::slice::from_raw_parts(text.bytes, text.length) };
            String::from_utf8(bytes.to_vec()).unwrap()
        };
        unsafe {
            oreoreime_core_free(&mut text);
            oreoreime_core_free(&mut text);
        }
        assert!(text.bytes.is_null());
        found
    }
    fn open(args: &[String]) -> (i32, u64, String) {
        let settings = serde_json::to_string(args).unwrap();
        let (mut handle, mut error) = (0, EMPTY);
        let status = unsafe {
            oreoreime_core_open(settings.as_ptr(), settings.len(), &mut handle, &mut error)
        };
        (status, handle, taken(error))
    }
    fn ask(handle: u64, request: &[u8]) -> (i32, String) {
        let mut answer = EMPTY;
        let status =
            unsafe { oreoreime_core_answer(handle, request.as_ptr(), request.len(), &mut answer) };
        (status, taken(answer))
    }
    #[test]
    fn answers_are_those_of_the_command_line() {
        let f = dictionary();
        let args = [
            "--dictionary".to_string(),
            f.path.to_string_lossy().into_owned(),
            "--weights".into(),
            serde_json::to_string(&weights()).unwrap(),
        ];
        let (status, handle, _) = open(&args);
        assert_eq!(status, OK);
        let mut direct = options::open(&args).unwrap();
        for request in [
            r#"{"reading":"あ","limit":100,"id":3}"#,
            r#"{"reading":"ああ","limit":1}"#,
            r#"{"reading":"ああ","limit":3,"final":true}"#,
            r#"{"reading":"亜","limit":5,"written":true}"#,
            r#"{"reading":"あ","limit":2,"among":["い"]}"#,
        ] {
            let parsed = serde_json::from_str(request).unwrap();
            let mut expected = respond(&mut direct, parsed, true).unwrap();
            let (status, text) = ask(handle, request.as_bytes());
            let mut found: serde_json::Value = serde_json::from_str(&text).unwrap();
            for value in [&mut expected, &mut found] {
                if let Some(value) = value.as_object_mut() {
                    value.remove("searchMilliseconds");
                }
            }
            assert_eq!((status, found), (OK, expected));
        }
        // Nothing is kept of protected and private input.
        let left = || {
            let shared = find(handle).unwrap();
            let slot = shared.engine.lock().unwrap();
            crate::tests::left(slot.as_ref().unwrap())
        };
        let before = left();
        for mark in ["protected", "private"] {
            let request = format!(r#"{{"reading":"いい","limit":9,"{mark}":true}}"#);
            assert_eq!(ask(handle, request.as_bytes()).0, OK);
            assert_eq!(left(), before);
        }
        // Nor of ordinary input once it is asked to forget.
        assert!(before.contains('あ'));
        assert_eq!(oreoreime_core_forget(handle), OK);
        assert_eq!(oreoreime_core_forget(0), INVALID);
        assert!(!left().contains('あ'));
        // Mistakes are reported, and the next request works.
        for wrong in [
            &b"nonsense"[..],
            b"\xff",
            b"{}",
            &vec![b' '; LONGEST_INPUT + 1],
        ] {
            assert_eq!(ask(handle, wrong).0, INVALID);
        }
        assert_eq!(
            ask(handle, r#"{"reading":"","limit":1}"#.as_bytes()).0,
            FAILED
        );
        assert_eq!(ask(0, b"{}").0, INVALID);
        assert_eq!(oreoreime_core_give_up(handle, 9), OK);
        let given_up = ask(handle, r#"{"reading":"あ","limit":1,"id":9}"#.as_bytes());
        assert!(given_up.0 == OK && given_up.1.contains("cancelled"));
        let next = ask(handle, r#"{"reading":"あ","limit":1,"id":10}"#.as_bytes());
        assert!(next.0 == OK && !next.1.contains("cancelled"));
        assert_eq!(oreoreime_core_close(handle), OK);
        assert_eq!(oreoreime_core_close(handle), INVALID);
        assert_eq!(oreoreime_core_close(0), INVALID);
        unsafe { oreoreime_core_free(std::ptr::null_mut()) };
    }
    #[test]
    fn there_is_one_engine_to_choose() {
        let f = dictionary();
        let mut args = vec![
            "--dictionary".to_string(),
            f.path.to_string_lossy().into_owned(),
            "--weights".into(),
            serde_json::to_string(&weights()).unwrap(),
        ];
        let (status, handle, _) = open(&args);
        assert_eq!(status, OK);
        // What a request said of an engine is not read.
        let plain = ask(handle, r#"{"reading":"あ","limit":3}"#.as_bytes());
        let named = ask(
            handle,
            r#"{"reading":"あ","limit":3,"engine":"other"}"#.as_bytes(),
        );
        let answer = |(status, text): (i32, String)| {
            assert_eq!(status, OK);
            let mut value: serde_json::Value = serde_json::from_str(&text).unwrap();
            value.as_object_mut().unwrap().remove("searchMilliseconds");
            value
        };
        let (plain, named) = (answer(plain), answer(named));
        assert!(plain.get("engine").is_none());
        assert_eq!(plain, named);
        // Nor is there a setting for it.
        args.extend(["--engine".into(), "v1".into()]);
        assert_eq!(open(&args).0, FAILED);
        assert_eq!(oreoreime_core_close(handle), OK);
    }
    #[test]
    fn failures_and_panics_stay_inside() {
        let (status, handle, error) = open(&["--dictionary".into(), "/nowhere".into()]);
        assert!(status == FAILED && handle == 0 && !error.is_empty());
        assert_eq!(open(&[]).0, FAILED);
        let mut text = EMPTY;
        assert_eq!(unsafe { guarded(&mut text, || panic!("test")) }, BROKEN);
        assert_eq!(taken(text), "Internal error");
        assert_eq!(quiet(|| panic!("test")), BROKEN);
        // An engine that a panic left half changed answers nothing more.
        let broken = Arc::new(Shared {
            engine: Mutex::new(None),
            given_up: Arc::default(),
        });
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        table().insert(number, broken);
        let request = r#"{"reading":"あ","limit":1}"#;
        assert_eq!(ask(number, request.as_bytes()).0, BROKEN);
        assert_eq!(oreoreime_core_forget(number), BROKEN);
        assert_eq!(oreoreime_core_give_up(number, 1), OK);
        assert_eq!(oreoreime_core_close(number), OK);
        assert_eq!(ask(number, request.as_bytes()).0, INVALID);
    }
    #[test]
    fn closing_gives_up_what_runs_and_frees_the_engine_after_it() {
        let f = dictionary();
        let args = [
            "--dictionary".to_string(),
            f.path.to_string_lossy().into_owned(),
            "--weights".into(),
            serde_json::to_string(&weights()).unwrap(),
        ];
        let (status, handle, _) = open(&args);
        assert_eq!(status, OK);
        // As a call does that found the engine before it was closed.
        let running = find(handle).unwrap();
        assert_eq!(oreoreime_core_close(handle), OK);
        assert!(find(handle).is_none());
        let mut slot = running.engine.lock().unwrap();
        let engine = slot.as_mut().unwrap();
        let request = serde_json::from_str(r#"{"reading":"あ","limit":1,"id":1}"#).unwrap();
        let answer = respond(engine, request, true).unwrap();
        assert_eq!(answer["cancelled"], true);
        drop(slot);
        let weak = Arc::downgrade(&running);
        drop(running);
        assert!(weak.upgrade().is_none());
    }
}
