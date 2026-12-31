//! Reads bzip2, in which Tatoeba is downloaded, by the library that macOS brings.
use crate::error::{refused, Result};
use std::ffi::{c_int, c_uint, c_void};

/// `bz_stream` of bzlib.h.
#[repr(C)]
struct Stream {
    next_in: *const u8,
    avail_in: c_uint,
    total_in: [c_uint; 2],
    next_out: *mut u8,
    avail_out: c_uint,
    total_out: [c_uint; 2],
    state: *mut c_void,
    allocate: *const c_void,
    free: *const c_void,
    opaque: *mut c_void,
}

#[link(name = "bz2")]
extern "C" {
    fn BZ2_bzDecompressInit(stream: *mut Stream, verbosity: c_int, small: c_int) -> c_int;
    fn BZ2_bzDecompress(stream: *mut Stream) -> c_int;
    fn BZ2_bzDecompressEnd(stream: *mut Stream) -> c_int;
}

const END: c_int = 4;
const PART: usize = 1 << 20;
/// No text that is read here is larger.
const LARGEST: usize = 4 << 30;

pub fn unpacked(bytes: &[u8]) -> Result<Vec<u8>> {
    let (mut left, mut found) = (bytes, Vec::new());
    // Several streams may follow each other.
    while !left.is_empty() {
        // SAFETY: zeros are what bzlib.h asks for before the start.
        let mut stream: Stream = unsafe { std::mem::zeroed() };
        if unsafe { BZ2_bzDecompressInit(&mut stream, 0, 0) } != 0 {
            return refused("bzip2 did not start");
        }
        let mut buffer = vec![0u8; PART];
        let state = loop {
            let part = left.len().min(PART);
            stream.next_in = left.as_ptr();
            stream.avail_in = part as c_uint;
            stream.next_out = buffer.as_mut_ptr();
            stream.avail_out = PART as c_uint;
            // SAFETY: both lengths are those of what the pointers lead to.
            let state = unsafe { BZ2_bzDecompress(&mut stream) };
            let taken = part - stream.avail_in as usize;
            let made = PART - stream.avail_out as usize;
            left = &left[taken..];
            found.extend_from_slice(&buffer[..made]);
            if state != 0 || (taken == 0 && made == 0) || found.len() > LARGEST {
                break state;
            }
        };
        // SAFETY: it was started above and is not used after this.
        unsafe { BZ2_bzDecompressEnd(&mut stream) };
        if state != END {
            return refused("not a whole file of bzip2");
        }
    }
    Ok(found)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::ffi::c_char;

    pub fn packed(bytes: &[u8]) -> Vec<u8> {
        extern "C" {
            fn BZ2_bzBuffToBuffCompress(
                to: *mut c_char,
                to_length: *mut c_uint,
                from: *const c_char,
                length: c_uint,
                size: c_int,
                verbosity: c_int,
                work: c_int,
            ) -> c_int;
        }
        let mut made = vec![0u8; bytes.len() + bytes.len() / 50 + 700];
        let mut length = made.len() as c_uint;
        // SAFETY: both lengths are those of the buffers.
        let state = unsafe {
            BZ2_bzBuffToBuffCompress(
                made.as_mut_ptr().cast(),
                &mut length,
                bytes.as_ptr().cast(),
                bytes.len() as c_uint,
                9,
                0,
                0,
            )
        };
        assert_eq!(state, 0);
        made.truncate(length as usize);
        made
    }

    #[test]
    fn what_was_packed_comes_back() {
        let text: Vec<u8> = (0..3_000_000u32)
            .map(|at| (at / 7 % 251) as u8 ^ (at >> 13) as u8)
            .collect();
        let one = packed(&text);
        assert!(unpacked(&one).unwrap() == text);
        let both = [one.clone(), packed(b"x")].concat();
        assert_eq!(unpacked(&both).unwrap().len(), text.len() + 1);
        assert!(unpacked(&one[..one.len() - 9]).is_err());
        assert!(unpacked(b"something else").is_err());
        assert!(unpacked(b"").unwrap().is_empty());
    }
}
