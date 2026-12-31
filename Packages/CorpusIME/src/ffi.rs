//! The engine for other languages. `include/oreoreime_core.h` is the contract.
//! Nothing but bytes, numbers and an opaque handle crosses the boundary, and no
//! panic does.
use crate::{
    options,
    protocol::{respond, Request},
    v2::EngineChoice,
    Engine,
};
use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};

const OK: i32 = 0;
const INVALID: i32 = 1;
const FAILED: i32 = 2;
const BROKEN: i32 = 3;
/// Bytes of settings or of a request, and of an answer.
const LONGEST_INPUT: usize = 1 << 16;
const LONGEST_OUTPUT: usize = 1 << 26;

pub struct Handle {
    /// Empty once a panic may have left the engine half changed.
    engine: Mutex<Option<Engine>>,
    /// Outside the lock, so that a request can be given up while it runs.
    given_up: Arc<AtomicU64>,
    /// The engine for requests that do not name one: `--engine`, or v1.
    chosen: EngineChoice,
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

#[no_mangle]
pub extern "C" fn oreoreime_core_version() -> u32 {
    1
}
/// # Safety
/// `settings` has `length` readable bytes; `handle` and `error` can be written.
#[no_mangle]
pub unsafe extern "C" fn oreoreime_core_open(
    settings: *const u8,
    length: usize,
    handle: *mut *mut Handle,
    error: *mut Text,
) -> i32 {
    if handle.is_null() {
        return INVALID;
    }
    *handle = std::ptr::null_mut();
    guarded(error, || {
        let args: Vec<String> = input(settings, length)
            .and_then(|text| serde_json::from_str(text).map_err(|e| e.to_string()))
            .map_err(|e| (INVALID, e))?;
        let chosen = EngineChoice::from_args(&args).map_err(|e| (INVALID, e))?;
        let engine = options::open(&args).map_err(|e| (FAILED, e))?;
        *handle = Box::into_raw(Box::new(Handle {
            chosen,
            given_up: engine.given_up.clone(),
            engine: Mutex::new(Some(engine)),
        }));
        Ok(String::new())
    })
}
/// # Safety
/// `handle` is open, `request` has `length` readable bytes, and `answer` can be
/// written.
#[no_mangle]
pub unsafe extern "C" fn oreoreime_core_answer(
    handle: *const Handle,
    request: *const u8,
    length: usize,
    answer: *mut Text,
) -> i32 {
    guarded(answer, || {
        let handle = handle.as_ref().ok_or((INVALID, "No engine".into()))?;
        let mut request: Request = input(request, length)
            .and_then(|text| serde_json::from_str(text).map_err(|e| e.to_string()))
            .map_err(|e| (INVALID, e))?;
        request.engine.get_or_insert(handle.chosen);
        let mut slot = handle.engine.lock().unwrap_or_else(|e| e.into_inner());
        // Put back only if there was no panic.
        let mut engine = slot.take().ok_or((BROKEN, "Engine is broken".into()))?;
        let found = respond(&mut engine, request, true);
        *slot = Some(engine);
        found.map(|v| v.to_string()).map_err(|e| (FAILED, e))
    })
}
/// # Safety
/// `handle` is open.
#[no_mangle]
pub unsafe extern "C" fn oreoreime_core_give_up(handle: *const Handle, request: u64) {
    if let Some(handle) = handle.as_ref() {
        handle.given_up.fetch_max(request, Ordering::Relaxed);
    }
}
/// # Safety
/// `handle` is open.
#[no_mangle]
pub unsafe extern "C" fn oreoreime_core_forget(handle: *const Handle) {
    if let Some(handle) = handle.as_ref() {
        let mut slot = handle.engine.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(engine) = slot.as_mut() {
            engine.forget();
        }
    }
}
/// # Safety
/// `text` was written by this library and not freed since.
#[no_mangle]
pub unsafe extern "C" fn oreoreime_core_free(text: *mut Text) {
    if let Some(text) = text.as_mut() {
        if !text.bytes.is_null() {
            drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(
                text.bytes,
                text.length,
            )));
        }
        text.bytes = std::ptr::null_mut();
        text.length = 0;
    }
}
/// # Safety
/// `handle` came from `oreoreime_core_open`, and no other call uses it any more.
#[no_mangle]
pub unsafe extern "C" fn oreoreime_core_close(handle: *mut Handle) {
    if !handle.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| drop(Box::from_raw(handle))));
    }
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
    fn open(args: &[String]) -> (i32, *mut Handle, String) {
        let settings = serde_json::to_string(args).unwrap();
        let (mut handle, mut error) = (std::ptr::null_mut(), EMPTY);
        let status = unsafe {
            oreoreime_core_open(settings.as_ptr(), settings.len(), &mut handle, &mut error)
        };
        (status, handle, taken(error))
    }
    fn ask(handle: *const Handle, request: &[u8]) -> (i32, String) {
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
            let slot = unsafe { &*handle }.engine.lock().unwrap();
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
        unsafe {
            oreoreime_core_forget(handle);
            oreoreime_core_forget(std::ptr::null());
        }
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
        assert_eq!(ask(std::ptr::null(), b"{}").0, INVALID);
        unsafe { oreoreime_core_give_up(handle, 9) };
        let given_up = ask(handle, r#"{"reading":"あ","limit":1,"id":9}"#.as_bytes());
        assert!(given_up.0 == OK && given_up.1.contains("cancelled"));
        let next = ask(handle, r#"{"reading":"あ","limit":1,"id":10}"#.as_bytes());
        assert!(next.0 == OK && !next.1.contains("cancelled"));
        unsafe {
            oreoreime_core_close(handle);
            oreoreime_core_close(std::ptr::null_mut());
            oreoreime_core_free(std::ptr::null_mut());
        }
    }
    #[test]
    fn the_engine_is_chosen_in_the_settings_or_the_request() {
        let f = dictionary();
        let mut args = vec![
            "--dictionary".to_string(),
            f.path.to_string_lossy().into_owned(),
            "--weights".into(),
            serde_json::to_string(&weights()).unwrap(),
        ];
        let (_, v1, _) = open(&args);
        args.extend(["--engine".into(), "v2".into()]);
        let (status, v2, _) = open(&args);
        assert_eq!(status, OK);
        let request = r#"{"reading":"あ","limit":3}"#;
        let answer = |handle| -> serde_json::Value {
            let (status, text) = ask(handle, request.as_bytes());
            assert_eq!(status, OK);
            serde_json::from_str(&text).unwrap()
        };
        let (mut old, mut new) = (answer(v1), answer(v2));
        assert!(old.get("engine").is_none());
        assert_eq!(new["engine"], "v2");
        // A request may still ask for v1 by name.
        let named = ask(v2, r#"{"reading":"あ","limit":3,"engine":"v1"}"#.as_bytes());
        assert!(!named.1.contains("engine"));
        for value in [&mut old, &mut new] {
            let value = value.as_object_mut().unwrap();
            for key in ["searchMilliseconds", "engine", "adapter", "typedFeatures"] {
                value.remove(key);
            }
            // v2 says how each path is made, for its ranking.
            for alternative in value["alternatives"].as_array_mut().into_iter().flatten() {
                alternative.as_object_mut().unwrap().remove("typed");
            }
        }
        assert_eq!(old, new);
        args.pop();
        args.push("v9".into());
        assert_eq!(open(&args).0, INVALID);
        unsafe {
            oreoreime_core_close(v1);
            oreoreime_core_close(v2);
        }
    }
    #[test]
    fn failures_and_panics_stay_inside() {
        let (status, handle, error) = open(&["--dictionary".into(), "/nowhere".into()]);
        assert!(status == FAILED && handle.is_null() && !error.is_empty());
        assert_eq!(open(&[]).0, FAILED);
        let mut text = EMPTY;
        assert_eq!(unsafe { guarded(&mut text, || panic!("test")) }, BROKEN);
        assert_eq!(taken(text), "Internal error");
        let broken = Handle {
            engine: Mutex::new(None),
            given_up: Arc::default(),
            chosen: EngineChoice::V1,
        };
        let request = r#"{"reading":"あ","limit":1}"#;
        assert_eq!(ask(&broken, request.as_bytes()).0, BROKEN);
    }
}
