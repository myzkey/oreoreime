//! The few calls that read the dictionary. Every system brings SQLite with it.
use std::ffi::{c_char, c_int, c_void};

#[cfg_attr(windows, link(name = "winsqlite3"))]
#[cfg_attr(not(windows), link(name = "sqlite3"))]
extern "C" {
    pub fn sqlite3_open_v2(
        p: *const c_char,
        db: *mut *mut c_void,
        flags: c_int,
        vfs: *const c_char,
    ) -> c_int;
    pub fn sqlite3_close(db: *mut c_void) -> c_int;
    pub fn sqlite3_prepare_v2(
        db: *mut c_void,
        sql: *const c_char,
        n: c_int,
        s: *mut *mut c_void,
        tail: *mut *const c_char,
    ) -> c_int;
    pub fn sqlite3_bind_text(
        s: *mut c_void,
        i: c_int,
        t: *const c_char,
        n: c_int,
        d: Option<unsafe extern "C" fn(*mut c_void)>,
    ) -> c_int;
    pub fn sqlite3_step(s: *mut c_void) -> c_int;
    pub fn sqlite3_reset(s: *mut c_void) -> c_int;
    pub fn sqlite3_clear_bindings(s: *mut c_void) -> c_int;
    pub fn sqlite3_finalize(s: *mut c_void) -> c_int;
    pub fn sqlite3_column_text(s: *mut c_void, i: c_int) -> *const u8;
    pub fn sqlite3_column_int(s: *mut c_void, i: c_int) -> c_int;
    pub fn sqlite3_column_double(s: *mut c_void, i: c_int) -> f64;
    pub fn sqlite3_threadsafe() -> c_int;
}
