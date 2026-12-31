//! SHA-256 of files, which may be gigabytes large.
use std::{io, path::Path};

#[cfg(target_os = "macos")]
pub fn file(path: &Path) -> io::Result<String> {
    use std::{ffi::c_void, io::Read};
    // CommonCrypto is a part of macOS, and uses what the processor has for this.
    #[repr(C, align(8))]
    struct Context([u8; 256]);
    extern "C" {
        fn CC_SHA256_Init(context: *mut Context) -> i32;
        fn CC_SHA256_Update(context: *mut Context, data: *const c_void, length: u32) -> i32;
        fn CC_SHA256_Final(digest: *mut u8, context: *mut Context) -> i32;
    }
    let mut stream = std::fs::File::open(path)?;
    // CC_SHA256_CTX has 104 bytes; there is room for more.
    let mut context = Context([0; 256]);
    let mut buffer = vec![0u8; 1 << 20];
    let mut digest = [0u8; 32];
    // SAFETY: the context is large and aligned enough, and set up before it is used;
    // each length is that of the buffer beside it.
    unsafe { CC_SHA256_Init(&mut context) };
    loop {
        let count = stream.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        unsafe { CC_SHA256_Update(&mut context, buffer.as_ptr().cast(), count as u32) };
    }
    unsafe { CC_SHA256_Final(digest.as_mut_ptr(), &mut context) };
    Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

#[cfg(not(target_os = "macos"))]
pub fn file(path: &Path) -> io::Result<String> {
    Ok(oreoreime_core::sha256::hex(&std::fs::read(path)?))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_file_has_the_hash_of_its_bytes() {
        let path = std::env::temp_dir().join(format!("ime-quality-hash-{}", std::process::id()));
        for length in [0, 3, 64, (2 << 20) + 5] {
            let bytes = vec![b'a'; length];
            std::fs::write(&path, &bytes).unwrap();
            assert_eq!(
                super::file(&path).unwrap(),
                oreoreime_core::sha256::hex(&bytes)
            );
        }
        std::fs::remove_file(&path).unwrap();
    }
}
