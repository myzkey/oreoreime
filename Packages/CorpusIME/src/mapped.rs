//! Read-only model files. They are mapped, not read: the system can drop their
//! pages at any time and share them, so they do not count as memory in use.
use crate::fast_hash::FastHasher;
use std::{ffi::c_void, fs, hash::Hasher, path::Path};

/// Whole files, read-only. `map` never sees an empty file, and `unmap` gets
/// exactly what `map` returned.
#[cfg(unix)]
mod system {
    use std::{
        ffi::{c_int, c_void},
        fs::File,
        os::fd::AsRawFd,
    };
    extern "C" {
        fn mmap(
            address: *mut c_void,
            length: usize,
            protection: c_int,
            flags: c_int,
            file: c_int,
            offset: i64,
        ) -> *mut c_void;
        fn munmap(address: *mut c_void, length: usize) -> c_int;
    }
    pub fn map(file: &File, length: usize) -> Option<*mut c_void> {
        // Shared, not private: nobody can write through it either way, and macOS
        // takes milliseconds to prepare a private mapping of a large file.
        // SAFETY: a new read-only mapping of an open file.
        let address = unsafe { mmap(std::ptr::null_mut(), length, 1, 1, file.as_raw_fd(), 0) };
        (address as isize != -1).then_some(address)
    }
    pub unsafe fn unmap(address: *mut c_void, length: usize) {
        munmap(address, length);
    }
}
#[cfg(windows)]
mod system {
    use std::{ffi::c_void, fs::File, os::windows::io::AsRawHandle, ptr::null};
    #[link(name = "kernel32")]
    extern "system" {
        fn CreateFileMappingW(
            file: *mut c_void,
            attributes: *const c_void,
            protection: u32,
            size_high: u32,
            size_low: u32,
            name: *const u16,
        ) -> *mut c_void;
        fn MapViewOfFile(
            mapping: *mut c_void,
            access: u32,
            offset_high: u32,
            offset_low: u32,
            length: usize,
        ) -> *mut c_void;
        fn UnmapViewOfFile(address: *const c_void) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }
    const PAGE_READONLY: u32 = 2;
    const FILE_MAP_READ: u32 = 4;
    pub fn map(file: &File, length: usize) -> Option<*mut c_void> {
        // SAFETY: the file is open; the view keeps the mapping alive after its
        // handle is closed.
        unsafe {
            let handle = file.as_raw_handle();
            let mapping = CreateFileMappingW(handle, null(), PAGE_READONLY, 0, 0, null());
            if mapping.is_null() {
                return None;
            }
            let address = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, length);
            CloseHandle(mapping);
            (!address.is_null()).then_some(address)
        }
    }
    pub unsafe fn unmap(address: *mut c_void, _length: usize) {
        UnmapViewOfFile(address);
    }
}

pub struct MappedFile {
    address: *mut c_void,
    length: usize,
}
// The mapping is read-only and valid until it is dropped.
unsafe impl Send for MappedFile {}
unsafe impl Sync for MappedFile {}
impl MappedFile {
    pub fn open(path: &Path) -> Result<Self, String> {
        let file = fs::File::open(path).map_err(|e| e.to_string())?;
        let length = file.metadata().map_err(|e| e.to_string())?.len();
        let length = usize::try_from(length).map_err(|_| "Model file too large")?;
        if length == 0 {
            return Err("Empty model file".into());
        }
        // Engine files are only ever replaced, never changed in place.
        let address = system::map(&file, length).ok_or("Mapping a model file failed")?;
        Ok(Self { address, length })
    }
    pub fn bytes(&self) -> &[u8] {
        // SAFETY: the mapping covers exactly this many readable bytes.
        unsafe { std::slice::from_raw_parts(self.address as *const u8, self.length) }
    }
}
impl Drop for MappedFile {
    fn drop(&mut self) {
        // SAFETY: mapped in `open` with this length, and unmapped once.
        unsafe { system::unmap(self.address, self.length) }
    }
}

/// A key and a value of 32 bits.
const ROW: usize = 12;
/// Finds rows of a mapped table by their key. Only a slot of 32 bits per row and
/// some spare ones are kept in memory: the row's number, and as much of the hash
/// as fits beside it, so that a missing key is hardly ever looked up in the file.
pub struct RowIndex {
    slots: Vec<u32>,
    bits: u32,
    start: usize,
}
impl RowIndex {
    /// `check` sees every row. Rows with the same key are an error.
    pub fn new(
        file: &MappedFile,
        start: usize,
        count: usize,
        mut check: impl FnMut(u64, u32) -> bool,
    ) -> Result<Self, String> {
        let end = count.checked_mul(ROW).and_then(|n| n.checked_add(start));
        if count >= 1 << 28 || end.is_none_or(|end| end > file.bytes().len()) {
            return Err("Invalid model table size".into());
        }
        let mut index = Self {
            slots: vec![0; count + count / 2 + 1],
            bits: usize::BITS - count.leading_zeros(),
            start,
        };
        for number in 0..count {
            let (key, value) = index.row(file, number);
            if !check(key, value) {
                return Err("Invalid model table".into());
            }
            let (mut slot, tag) = index.place(key);
            while index.slots[slot] != 0 {
                if index.number(slot, tag).map(|n| index.row(file, n).0) == Some(key) {
                    return Err("Repeated key in model table".into());
                }
                slot = (slot + 1) % index.slots.len();
            }
            index.slots[slot] = tag | (number as u32 + 1);
        }
        Ok(index)
    }
    pub fn get(&self, file: &MappedFile, key: u64) -> Option<u32> {
        let (mut slot, tag) = self.place(key);
        while self.slots[slot] != 0 {
            if let Some(number) = self.number(slot, tag) {
                let (found, value) = self.row(file, number);
                if found == key {
                    return Some(value);
                }
            }
            slot += 1;
            if slot == self.slots.len() {
                slot = 0;
            }
        }
        None
    }
    fn place(&self, key: u64) -> (usize, u32) {
        let mut hasher = FastHasher::default();
        hasher.write_u64(key);
        let hash = hasher.finish();
        let slot = ((hash as u128 * self.slots.len() as u128) >> 64) as usize;
        (slot, (hash as u32) << self.bits)
    }
    fn number(&self, slot: usize, tag: u32) -> Option<usize> {
        let mask = (1 << self.bits) - 1;
        let value = self.slots[slot];
        (value & !mask == tag).then(|| (value & mask) as usize - 1)
    }
    fn row(&self, file: &MappedFile, number: usize) -> (u64, u32) {
        let row = &file.bytes()[self.start + number * ROW..][..ROW];
        (
            u64::from_le_bytes(row[..8].try_into().unwrap()),
            u32::from_le_bytes(row[8..].try_into().unwrap()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn table(rows: &[(u64, u32)]) -> (std::path::PathBuf, MappedFile) {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let number = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("oreoreime-rows-{}-{number}", std::process::id()));
        let mut bytes = vec![7; 5];
        for (key, value) in rows {
            bytes.extend(key.to_le_bytes());
            bytes.extend(value.to_le_bytes());
        }
        fs::write(&path, bytes).unwrap();
        let file = MappedFile::open(&path).unwrap();
        (path, file)
    }
    #[test]
    fn every_row_is_found_and_nothing_else() {
        let rows: Vec<_> = (0..5000u64).map(|i| (i * i * 977 + 3, i as u32)).collect();
        let (path, file) = table(&rows);
        let index = RowIndex::new(&file, 5, rows.len(), |_, _| true).unwrap();
        for (key, value) in &rows {
            assert_eq!(index.get(&file, *key), Some(*value));
            assert_eq!(index.get(&file, key + 1), None);
        }
        fs::remove_file(path).unwrap();
    }
    #[test]
    fn damaged_tables_are_refused() {
        let (path, file) = table(&[(1, 1), (2, 2), (1, 3)]);
        assert!(RowIndex::new(&file, 5, 3, |_, _| true).is_err());
        assert!(RowIndex::new(&file, 5, 4, |_, _| true).is_err());
        assert!(RowIndex::new(&file, 5, 2, |key, _| key != 2).is_err());
        let empty = RowIndex::new(&file, 5, 0, |_, _| true).unwrap();
        assert_eq!(empty.get(&file, 1), None);
        fs::remove_file(path).unwrap();
    }
}
