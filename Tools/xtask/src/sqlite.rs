//! What is needed to write a database with the SQLite that these systems bring with
//! them. New databases only; nothing here reads one.
use crate::failure::{Failure, Result};
use crate::files;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::Path;
use std::ptr::{null, null_mut};

#[cfg_attr(windows, link(name = "winsqlite3"))]
#[cfg_attr(not(windows), link(name = "sqlite3"))]
extern "C" {
    fn sqlite3_open(path: *const c_char, database: *mut *mut c_void) -> c_int;
    fn sqlite3_close(database: *mut c_void) -> c_int;
    fn sqlite3_errmsg(database: *mut c_void) -> *const c_char;
    fn sqlite3_exec(
        database: *mut c_void,
        sql: *const c_char,
        row: *const c_void,
        context: *mut c_void,
        message: *mut *mut c_char,
    ) -> c_int;
    fn sqlite3_prepare_v2(
        database: *mut c_void,
        sql: *const c_char,
        length: c_int,
        statement: *mut *mut c_void,
        rest: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_bind_text(
        statement: *mut c_void,
        at: c_int,
        text: *const c_char,
        length: c_int,
        free: isize,
    ) -> c_int;
    fn sqlite3_bind_int64(statement: *mut c_void, at: c_int, number: i64) -> c_int;
    fn sqlite3_bind_double(statement: *mut c_void, at: c_int, number: f64) -> c_int;
    fn sqlite3_step(statement: *mut c_void) -> c_int;
    fn sqlite3_reset(statement: *mut c_void) -> c_int;
    fn sqlite3_finalize(statement: *mut c_void) -> c_int;
}

const DONE: c_int = 101;
/// SQLite copies the text before the call returns.
const COPIED: isize = -1;

fn text(text: &str) -> Result<CString> {
    CString::new(text).map_err(|e| Failure::from(e.to_string()))
}

pub struct Database(*mut c_void);

impl Database {
    /// The file must not be there yet.
    pub fn create(path: &Path) -> Result<Self> {
        if path.symlink_metadata().is_ok() {
            return Err(format!("{}: exists already", path.display()).into());
        }
        let name = text(&files::path_text(path)?)?;
        let mut database = null_mut();
        // SAFETY: the name ends with a zero and outlives the call. What was opened is
        // closed when this is dropped, whether opening it succeeded or not.
        let code = unsafe { sqlite3_open(name.as_ptr(), &mut database) };
        let database = Self(database);
        database.checked(code, 0)?;
        Ok(database)
    }

    fn checked(&self, code: c_int, wanted: c_int) -> Result<()> {
        if code == wanted {
            return Ok(());
        }
        if self.0.is_null() {
            return Err("SQLite failed: no memory".into());
        }
        // SAFETY: the message is a text of SQLite's that holds until the next call.
        let message = unsafe { CStr::from_ptr(sqlite3_errmsg(self.0)) };
        Err(format!("SQLite failed: {}", message.to_string_lossy()).into())
    }

    /// Statements that give nothing back.
    pub fn run(&self, sql: &str) -> Result<()> {
        let sql = text(sql)?;
        // SAFETY: the database is open, and the text ends with a zero.
        let code = unsafe { sqlite3_exec(self.0, sql.as_ptr(), null(), null_mut(), null_mut()) };
        self.checked(code, 0)
    }

    pub fn statement(&self, sql: &str) -> Result<Statement<'_>> {
        let sql = text(sql)?;
        let mut statement = null_mut();
        // SAFETY: as in `run`; the statement is given back when it is dropped, which is
        // before the database is closed.
        let code =
            unsafe { sqlite3_prepare_v2(self.0, sql.as_ptr(), -1, &mut statement, null_mut()) };
        let statement = Statement {
            database: self,
            statement,
        };
        self.checked(code, 0)?;
        Ok(statement)
    }

    /// Says when something was not written to the end.
    pub fn close(self) -> Result<()> {
        // SAFETY: open, without statements, and not used after this.
        let code = unsafe { sqlite3_close(self.0) };
        self.checked(code, 0)?;
        std::mem::forget(self);
        Ok(())
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        // SAFETY: closed once; nothing is done for a null.
        unsafe { sqlite3_close(self.0) };
    }
}

pub enum Cell<'a> {
    Text(&'a str),
    Whole(i64),
    Real(f64),
}

pub struct Statement<'a> {
    database: &'a Database,
    statement: *mut c_void,
}

impl Statement<'_> {
    /// Runs it once with these values.
    pub fn row(&mut self, cells: &[Cell]) -> Result<()> {
        for (cell, at) in cells.iter().zip(1..) {
            // SAFETY: the statement is valid, and the text is copied before it ends.
            let code = unsafe {
                match cell {
                    Cell::Text(text) => {
                        let length = c_int::try_from(text.len()).map_err(|_| "Too long a text")?;
                        sqlite3_bind_text(self.statement, at, text.as_ptr().cast(), length, COPIED)
                    }
                    Cell::Whole(number) => sqlite3_bind_int64(self.statement, at, *number),
                    Cell::Real(number) => sqlite3_bind_double(self.statement, at, *number),
                }
            };
            self.database.checked(code, 0)?;
        }
        // SAFETY: as above.
        let (done, reset) =
            unsafe { (sqlite3_step(self.statement), sqlite3_reset(self.statement)) };
        self.database
            .checked(if done == DONE { reset } else { done }, 0)
    }
}

impl Drop for Statement<'_> {
    fn drop(&mut self) {
        // SAFETY: given back once; nothing is done for a null.
        unsafe { sqlite3_finalize(self.statement) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_wrong_is_an_error() {
        let folder = crate::testing::Folder::new();
        let path = folder.path("a");
        let database = Database::create(&path).unwrap();
        database
            .run("CREATE TABLE a(b TEXT PRIMARY KEY, c REAL)")
            .unwrap();
        assert!(database.run("nonsense").is_err());
        assert!(database.statement("INSERT INTO b VALUES (?)").is_err());
        let mut insert = database.statement("INSERT INTO a VALUES (?,?)").unwrap();
        insert.row(&[Cell::Text("x"), Cell::Real(0.5)]).unwrap();
        // The same key again.
        assert!(insert.row(&[Cell::Text("x"), Cell::Whole(1)]).is_err());
        insert.row(&[Cell::Text("y"), Cell::Whole(1)]).unwrap();
        drop(insert);
        database.close().unwrap();
        assert!(Database::create(&path).is_err());
        assert!(Database::create(&folder.path("none/a")).is_err());
    }
}
