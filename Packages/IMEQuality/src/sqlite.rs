//! The few calls to SQLite that the working database needs. macOS brings the library
//! with it, so there is no crate for it. What a row holds are values as in JSON.
use crate::{
    error::{Error, Result},
    value::Value,
};
use std::{
    cell::RefCell,
    collections::HashMap,
    ffi::{c_char, c_int, c_void, CStr, CString},
    path::Path,
    ptr::null_mut,
    rc::Rc,
};

type Destructor = Option<unsafe extern "C" fn(*mut c_void)>;

#[link(name = "sqlite3")]
extern "C" {
    fn sqlite3_open_v2(p: *const c_char, d: *mut *mut c_void, f: c_int, v: *const c_char) -> c_int;
    fn sqlite3_close(db: *mut c_void) -> c_int;
    fn sqlite3_busy_timeout(db: *mut c_void, milliseconds: c_int) -> c_int;
    fn sqlite3_errmsg(db: *mut c_void) -> *const c_char;
    fn sqlite3_get_autocommit(db: *mut c_void) -> c_int;
    fn sqlite3_last_insert_rowid(db: *mut c_void) -> i64;
    fn sqlite3_changes(db: *mut c_void) -> c_int;
    fn sqlite3_exec(
        db: *mut c_void,
        sql: *const c_char,
        each: *const c_void,
        with: *mut c_void,
        error: *mut *mut c_char,
    ) -> c_int;
    fn sqlite3_prepare_v2(
        db: *mut c_void,
        sql: *const c_char,
        n: c_int,
        s: *mut *mut c_void,
        tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_finalize(s: *mut c_void) -> c_int;
    fn sqlite3_reset(s: *mut c_void) -> c_int;
    fn sqlite3_step(s: *mut c_void) -> c_int;
    fn sqlite3_bind_parameter_count(s: *mut c_void) -> c_int;
    fn sqlite3_bind_null(s: *mut c_void, i: c_int) -> c_int;
    fn sqlite3_bind_int64(s: *mut c_void, i: c_int, v: i64) -> c_int;
    fn sqlite3_bind_double(s: *mut c_void, i: c_int, v: f64) -> c_int;
    fn sqlite3_bind_text(
        s: *mut c_void,
        i: c_int,
        t: *const c_char,
        n: c_int,
        d: Destructor,
    ) -> c_int;
    fn sqlite3_column_count(s: *mut c_void) -> c_int;
    fn sqlite3_column_name(s: *mut c_void, i: c_int) -> *const c_char;
    fn sqlite3_column_type(s: *mut c_void, i: c_int) -> c_int;
    fn sqlite3_column_int64(s: *mut c_void, i: c_int) -> i64;
    fn sqlite3_column_double(s: *mut c_void, i: c_int) -> f64;
    fn sqlite3_column_text(s: *mut c_void, i: c_int) -> *const u8;
    fn sqlite3_column_bytes(s: *mut c_void, i: c_int) -> c_int;
    fn sqlite3_backup_init(
        to: *mut c_void,
        name: *const c_char,
        from: *mut c_void,
        its: *const c_char,
    ) -> *mut c_void;
    fn sqlite3_backup_step(backup: *mut c_void, pages: c_int) -> c_int;
    fn sqlite3_backup_finish(backup: *mut c_void) -> c_int;
}

const ROW: c_int = 100;
const DONE: c_int = 101;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
}

pub struct Database {
    raw: *mut c_void,
    /// Statements that are ready to be used again, by their text.
    ready: RefCell<HashMap<String, *mut c_void>>,
}

pub struct Row {
    names: Rc<Vec<String>>,
    pub cells: Vec<Value>,
}

impl Row {
    /// The text of a column, and nothing for what is no text.
    pub fn text(&self, name: &str) -> &str {
        self[name].as_str().unwrap_or_default()
    }

    pub fn int(&self, name: &str) -> i64 {
        self[name].as_int().unwrap_or_default()
    }

    /// The candidate that a row is about.
    pub fn key(&self) -> (String, String) {
        let part = |name| self.text(name).to_owned();
        (part("key_reading"), part("key_surface"))
    }

    /// All columns by their names, in order.
    pub fn object(&self) -> Value {
        let pairs = self.names.iter().cloned().zip(self.cells.iter().cloned());
        pairs.collect::<crate::value::Map>().into()
    }
}

/// A column that a query does not have is null.
impl std::ops::Index<&str> for Row {
    type Output = Value;
    fn index(&self, name: &str) -> &Value {
        let at = self.names.iter().position(|other| other == name);
        at.map_or(&Value::Null, |at| &self.cells[at])
    }
}

impl Database {
    pub fn open(path: &Path, access: Access) -> Result<Self> {
        let name = path.to_str().and_then(|name| CString::new(name).ok());
        let name =
            name.ok_or_else(|| Error::Unusable(format!("{}: not a name", path.display())))?;
        let flags = match access {
            Access::Read => 1,
            Access::Write => 2,
        };
        Self::connect(&name, flags)
    }

    pub fn in_memory() -> Result<Self> {
        Self::connect(c":memory:", 2 | 4)
    }

    fn connect(name: &CStr, flags: c_int) -> Result<Self> {
        let mut raw = null_mut();
        // SAFETY: the name ends with a zero, and `raw` is there to be written to.
        let code = unsafe { sqlite3_open_v2(name.as_ptr(), &mut raw, flags, std::ptr::null()) };
        let made = Self {
            raw,
            ready: RefCell::default(),
        };
        if code != 0 {
            return Err(made.error());
        }
        // SAFETY: the connection was opened above.
        unsafe { sqlite3_busy_timeout(raw, 10_000) };
        Ok(made)
    }

    fn error(&self) -> Error {
        // SAFETY: SQLite gives a text also for a connection that was not made.
        let text = unsafe { CStr::from_ptr(sqlite3_errmsg(self.raw)) };
        Error::Unusable(text.to_string_lossy().into_owned())
    }

    fn check(&self, code: c_int) -> Result<()> {
        if code == 0 {
            Ok(())
        } else {
            Err(self.error())
        }
    }

    /// Any number of statements without values.
    pub fn script(&self, sql: &str) -> Result<()> {
        let sql = CString::new(sql).map_err(|e| Error::Unusable(e.to_string()))?;
        // SAFETY: the connection is open, the text ends with a zero, and nothing is
        // called for the rows.
        self.check(unsafe {
            sqlite3_exec(
                self.raw,
                sql.as_ptr(),
                std::ptr::null(),
                null_mut(),
                null_mut(),
            )
        })
    }

    fn prepared(&self, sql: &str) -> Result<*mut c_void> {
        if let Some(found) = self.ready.borrow_mut().remove(sql) {
            return Ok(found);
        }
        let mut statement = null_mut();
        // SAFETY: the length is that of the text; the tail is not asked for.
        self.check(unsafe {
            sqlite3_prepare_v2(
                self.raw,
                sql.as_ptr().cast(),
                sql.len() as c_int,
                &mut statement,
                null_mut(),
            )
        })?;
        Ok(statement)
    }

    /// Calls `each` for every row.
    pub fn each(
        &self,
        sql: &str,
        values: &[Value],
        mut each: impl FnMut(Row) -> Result<()>,
    ) -> Result<()> {
        let statement = self.prepared(sql)?;
        let done = self.step(statement, values, &mut each);
        // SAFETY: the statement is one of this connection. What went wrong is known.
        unsafe { sqlite3_reset(statement) };
        let before = self.ready.borrow_mut().insert(sql.to_owned(), statement);
        if let Some(before) = before {
            // SAFETY: the same query was asked inside of itself; one of them is enough.
            unsafe { sqlite3_finalize(before) };
        }
        done
    }

    fn step(
        &self,
        statement: *mut c_void,
        values: &[Value],
        each: &mut dyn FnMut(Row) -> Result<()>,
    ) -> Result<()> {
        // SAFETY (all calls here): the statement belongs to the open connection, texts
        // are bound with their lengths and outlive the steps, and columns are only read
        // after a step that gave a row, up to their count.
        if unsafe { sqlite3_bind_parameter_count(statement) } != values.len() as c_int {
            return Err(Error::Unusable("a query with other values".into()));
        }
        for (at, value) in values.iter().enumerate() {
            let at = at as c_int + 1;
            self.check(unsafe {
                match value {
                    Value::Null => sqlite3_bind_null(statement, at),
                    Value::Bool(value) => sqlite3_bind_int64(statement, at, i64::from(*value)),
                    Value::Int(value) => sqlite3_bind_int64(statement, at, *value),
                    Value::Float(value) => sqlite3_bind_double(statement, at, *value),
                    Value::Text(value) => sqlite3_bind_text(
                        statement,
                        at,
                        value.as_ptr().cast(),
                        value.len() as c_int,
                        None,
                    ),
                    Value::List(_) | Value::Map(_) => 1,
                }
            })?;
        }
        let count = unsafe { sqlite3_column_count(statement) };
        let names = (0..count)
            .map(|at| unsafe { CStr::from_ptr(sqlite3_column_name(statement, at)) })
            .map(|name| name.to_string_lossy().into_owned());
        let names = Rc::new(names.collect::<Vec<_>>());
        loop {
            match unsafe { sqlite3_step(statement) } {
                ROW => {}
                DONE => return Ok(()),
                _ => return Err(self.error()),
            }
            let cells = (0..count).map(|at| Self::cell(statement, at));
            each(Row {
                names: names.clone(),
                cells: cells.collect::<Result<_>>()?,
            })?;
        }
    }

    fn cell(statement: *mut c_void, at: c_int) -> Result<Value> {
        // SAFETY: only called for a column of the row that the statement is at. The text
        // is copied before the next step, and its length is asked for after it.
        unsafe {
            Ok(match sqlite3_column_type(statement, at) {
                1 => Value::Int(sqlite3_column_int64(statement, at)),
                2 => Value::Float(sqlite3_column_double(statement, at)),
                5 => Value::Null,
                _ => {
                    let start = sqlite3_column_text(statement, at);
                    let length = sqlite3_column_bytes(statement, at) as usize;
                    let bytes = if start.is_null() {
                        &[]
                    } else {
                        std::slice::from_raw_parts(start, length)
                    };
                    let text = std::str::from_utf8(bytes);
                    let text = text.map_err(|_| Error::Unusable("a text is not UTF-8".into()))?;
                    Value::Text(text.to_owned())
                }
            })
        }
    }

    pub fn all(&self, sql: &str, values: &[Value]) -> Result<Vec<Row>> {
        let mut rows = Vec::new();
        self.each(sql, values, |row| {
            rows.push(row);
            Ok(())
        })?;
        Ok(rows)
    }

    /// The first row, if there is any.
    pub fn first(&self, sql: &str, values: &[Value]) -> Result<Option<Row>> {
        Ok(self.all(sql, values)?.into_iter().next())
    }

    /// How many rows were changed.
    pub fn execute(&self, sql: &str, values: &[Value]) -> Result<usize> {
        self.each(sql, values, |_| Ok(()))?;
        // SAFETY: the connection is open.
        Ok(unsafe { sqlite3_changes(self.raw) } as usize)
    }

    /// The number of the row that was added last.
    pub fn last(&self) -> i64 {
        // SAFETY: the connection is open.
        unsafe { sqlite3_last_insert_rowid(self.raw) }
    }

    /// Everything as it is now into another, empty one.
    pub fn copy_to(&self, other: &Self) -> Result<()> {
        // SAFETY: both connections are open, the names end with a zero, and the copy is
        // finished before either can be closed. It keeps what went wrong for `other`.
        let code = unsafe {
            let main = c"main".as_ptr();
            let backup = sqlite3_backup_init(other.raw, main, self.raw, main);
            if backup.is_null() {
                return Err(other.error());
            }
            sqlite3_backup_step(backup, -1);
            sqlite3_backup_finish(backup)
        };
        other.check(code)
    }

    /// All or nothing. May be nested; the outermost one decides.
    pub fn transaction<T>(&self, work: impl FnOnce() -> Result<T>) -> Result<T> {
        // SAFETY: the connection is open.
        let inside = || unsafe { sqlite3_get_autocommit(self.raw) } == 0;
        if inside() {
            return work();
        }
        self.script("BEGIN IMMEDIATE")?;
        let done = work().and_then(|found| self.script("COMMIT").map(|()| found));
        if done.is_err() && inside() {
            self.script("ROLLBACK")?;
        }
        done
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        // SAFETY: nothing uses the statements or the connection after this.
        unsafe {
            for (_, statement) in self.ready.borrow_mut().drain() {
                sqlite3_finalize(statement);
            }
            sqlite3_close(self.raw);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_come_back_as_they_were() {
        let db = Database::in_memory().unwrap();
        db.script("CREATE TABLE t(a, b TEXT, c REAL); CREATE INDEX i ON t(a);")
            .unwrap();
        let values = [
            Value::Int(1 << 40),
            Value::from("漢\0字"),
            Value::Float(0.1),
        ];
        for _ in 0..2 {
            assert_eq!(
                db.execute("INSERT INTO t VALUES(?,?,?)", &values).unwrap(),
                1
            );
        }
        assert_eq!(db.last(), 2);
        let row = db
            .first("SELECT a,b,c,NULL AS d FROM t", &[])
            .unwrap()
            .unwrap();
        assert_eq!(row.cells[..3], values);
        assert!(row["d"].is_null() && row["nothing"].is_null());
        assert_eq!((row.int("a"), row.text("b")), (1 << 40, "漢\0字"));
        assert!(db.all("SELECT * FROM nowhere", &[]).is_err());
        assert!(db.all("SELECT ?", &[]).is_err());
    }

    #[test]
    fn all_or_nothing() {
        let db = Database::in_memory().unwrap();
        db.script("CREATE TABLE t(a)").unwrap();
        let add = || db.execute("INSERT INTO t VALUES(1)", &[]);
        let failed: Result<()> = db.transaction(|| {
            add()?;
            db.transaction(add)?;
            Err(Error::Refused("no".into()))
        });
        assert!(failed.is_err());
        assert!(db.all("SELECT * FROM t", &[]).unwrap().is_empty());
        db.transaction(add).unwrap();
        assert_eq!(db.all("SELECT * FROM t", &[]).unwrap().len(), 1);
    }
}
