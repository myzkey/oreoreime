//! gzip by the zlib that macOS brings with it: the bytes are those that Python's
//! `gzip` writes with the same library.
use crate::error::{refused, unusable, Result};
use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void};

/// `z_stream` of zlib.h.
#[repr(C)]
struct Stream {
    next_in: *const u8,
    avail_in: c_uint,
    total_in: c_ulong,
    next_out: *mut u8,
    avail_out: c_uint,
    total_out: c_ulong,
    message: *const c_char,
    state: *mut c_void,
    allocate: *const c_void,
    free: *const c_void,
    opaque: *mut c_void,
    kind: c_int,
    adler: c_ulong,
    reserved: c_ulong,
}

#[link(name = "z")]
extern "C" {
    fn deflateInit2_(
        stream: *mut Stream,
        level: c_int,
        method: c_int,
        window: c_int,
        memory: c_int,
        strategy: c_int,
        version: *const c_char,
        size: c_int,
    ) -> c_int;
    fn deflate(stream: *mut Stream, flush: c_int) -> c_int;
    fn deflateEnd(stream: *mut Stream) -> c_int;
    fn inflateInit2_(
        stream: *mut Stream,
        window: c_int,
        version: *const c_char,
        size: c_int,
    ) -> c_int;
    fn inflate(stream: *mut Stream, flush: c_int) -> c_int;
    fn inflateEnd(stream: *mut Stream) -> c_int;
    fn crc32(start: c_ulong, bytes: *const u8, length: c_uint) -> c_ulong;
}

/// The checksum of zlib, of anything shorter than 4 GB.
pub fn checksum(bytes: &[u8]) -> u32 {
    // SAFETY: the length is that of the bytes.
    unsafe { crc32(0, bytes.as_ptr(), bytes.len() as c_uint) as u32 }
}

const SIZE: c_int = size_of::<Stream>() as c_int;
const VERSION: *const c_char = c"1.2.11".as_ptr();
/// The largest window, and 16 for the header and the checksum of gzip.
const GZIP: c_int = 15 + 16;
const FINISH: c_int = 4;
const PART: usize = 1 << 18;

fn empty() -> Stream {
    // SAFETY: zeros are what zlib.h asks for before the start: no input and its own
    // way to get memory.
    unsafe { std::mem::zeroed() }
}

pub fn packed(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut stream = empty();
    // SAFETY: the stream is as zlib expects it, with its size.
    if unsafe { deflateInit2_(&mut stream, 6, 8, GZIP, 8, 0, VERSION, SIZE) } != 0 {
        return unusable("zlib did not start");
    }
    let mut found = Vec::new();
    let mut part = vec![0u8; PART];
    let mut chunks = bytes.chunks(1 << 30).peekable();
    let mut code = 0;
    while code == 0 {
        if stream.avail_in == 0 {
            if let Some(chunk) = chunks.next() {
                (stream.next_in, stream.avail_in) = (chunk.as_ptr(), chunk.len() as c_uint);
            }
        }
        (stream.next_out, stream.avail_out) = (part.as_mut_ptr(), PART as c_uint);
        let flush = if chunks.peek().is_none() { FINISH } else { 0 };
        // SAFETY: both ends point to memory of the lengths beside them.
        code = unsafe { deflate(&mut stream, flush) };
        found.extend_from_slice(&part[..PART - stream.avail_out as usize]);
    }
    // SAFETY: started above, and not used after this.
    unsafe { deflateEnd(&mut stream) };
    if code != 1 {
        return unusable("zlib did not finish");
    }
    // No time and no system, only the level, as Python writes it.
    found[9] = 255;
    Ok(found)
}

/// What is not whole, or larger than `limit`, is refused.
pub fn unpacked(bytes: &[u8], limit: usize) -> Result<Vec<u8>> {
    let mut stream = empty();
    // SAFETY: as in `packed`.
    if unsafe { inflateInit2_(&mut stream, GZIP, VERSION, SIZE) } != 0 {
        return unusable("zlib did not start");
    }
    let mut found = Vec::new();
    let mut part = vec![0u8; PART];
    let mut chunks = bytes.chunks(1 << 30);
    let whole = loop {
        if stream.avail_in == 0 {
            match chunks.next() {
                Some(chunk) => {
                    (stream.next_in, stream.avail_in) = (chunk.as_ptr(), chunk.len() as c_uint);
                }
                None => break false,
            }
        }
        (stream.next_out, stream.avail_out) = (part.as_mut_ptr(), PART as c_uint);
        // SAFETY: both ends point to memory of the lengths beside them.
        let code = unsafe { inflate(&mut stream, 0) };
        found.extend_from_slice(&part[..PART - stream.avail_out as usize]);
        if code != 0 || found.len() > limit {
            break code == 1 && found.len() <= limit;
        }
    };
    // SAFETY: started above, and not used after this.
    unsafe { inflateEnd(&mut stream) };
    if whole {
        Ok(found)
    } else {
        refused("not a whole gzip file, or too large")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_packed_comes_back() {
        for length in [0, 1, PART - 1, 3 * PART + 7] {
            let bytes: Vec<u8> = (0..length).map(|i| (i * i % 251) as u8).collect();
            let small = packed(&bytes).unwrap();
            assert_eq!(unpacked(&small, length).unwrap(), bytes);
            assert!(unpacked(&small[..small.len() - 1], length).is_err());
            assert!(length == 0 || unpacked(&small, length - 1).is_err());
        }
        assert!(unpacked(b"\x1f\x8bnothing", 100).is_err());
    }

    #[test]
    fn the_checksum_is_that_of_zlib() {
        assert_eq!(checksum("今日は".as_bytes()), 821176358);
        assert_eq!(checksum(b""), 0);
    }

    #[test]
    fn the_bytes_are_those_of_python() {
        // gzip.compress(b'ab' * 100, 6, mtime=0) by Python 3.14.
        let wanted = "1f8b08000000000000ff4b4c4a1c161000f42dba82c8000000";
        let found: String = packed(&b"ab".repeat(100))
            .unwrap()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(found, wanted);
    }
}
