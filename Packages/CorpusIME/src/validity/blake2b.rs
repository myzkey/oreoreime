//! BLAKE2b (RFC 7693) of 8 bytes and without a key, as `hashlib.blake2b(text,
//! digest_size=8)`: the lexicon finds words by it. It guards nothing.

const IV: [u64; 8] = [
    0x6a09e667f3bcc908,
    0xbb67ae8584caa73b,
    0x3c6ef372fe94f82b,
    0xa54ff53a5f1d36f1,
    0x510e527fade682d1,
    0x9b05688c2b3e6c1f,
    0x1f83d9abfb41bd6b,
    0x5be0cd19137e2179,
];
const SIGMA: [[usize; 16]; 10] = [
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
    [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
    [11, 8, 12, 0, 5, 2, 15, 13, 10, 14, 3, 6, 7, 1, 9, 4],
    [7, 9, 3, 1, 13, 12, 11, 14, 2, 6, 5, 10, 4, 0, 15, 8],
    [9, 0, 5, 7, 2, 4, 10, 15, 14, 1, 11, 12, 6, 8, 3, 13],
    [2, 12, 6, 10, 0, 11, 8, 3, 4, 13, 7, 5, 15, 14, 1, 9],
    [12, 5, 1, 15, 14, 13, 4, 10, 0, 7, 6, 3, 9, 2, 8, 11],
    [13, 11, 7, 14, 12, 1, 3, 9, 5, 0, 15, 4, 8, 6, 2, 10],
    [6, 15, 14, 9, 11, 3, 0, 8, 12, 2, 13, 7, 1, 4, 10, 5],
    [10, 2, 8, 4, 7, 6, 1, 5, 15, 11, 9, 14, 3, 12, 13, 0],
];
/// The parameters: 8 bytes of digest, no key, no tree.
const PARAMETERS: u64 = 0x0101_0008;
const BLOCK: usize = 128;

fn compress(state: &mut [u64; 8], block: &[u8], length: u128, last: bool) {
    let mut m = [0u64; 16];
    for (word, bytes) in m.iter_mut().zip(block.chunks(8)) {
        let mut eight = [0; 8];
        eight[..bytes.len()].copy_from_slice(bytes);
        *word = u64::from_le_bytes(eight);
    }
    let mut v = [0u64; 16];
    v[..8].copy_from_slice(state);
    v[8..].copy_from_slice(&IV);
    v[12] ^= length as u64;
    v[13] ^= (length >> 64) as u64;
    if last {
        v[14] = !v[14];
    }
    let mut mix = |a: usize, b: usize, c: usize, d: usize, x: u64, y: u64| {
        v[a] = v[a].wrapping_add(v[b]).wrapping_add(x);
        v[d] = (v[d] ^ v[a]).rotate_right(32);
        v[c] = v[c].wrapping_add(v[d]);
        v[b] = (v[b] ^ v[c]).rotate_right(24);
        v[a] = v[a].wrapping_add(v[b]).wrapping_add(y);
        v[d] = (v[d] ^ v[a]).rotate_right(16);
        v[c] = v[c].wrapping_add(v[d]);
        v[b] = (v[b] ^ v[c]).rotate_right(63);
    };
    for round in 0..12 {
        let s = &SIGMA[round % 10];
        mix(0, 4, 8, 12, m[s[0]], m[s[1]]);
        mix(1, 5, 9, 13, m[s[2]], m[s[3]]);
        mix(2, 6, 10, 14, m[s[4]], m[s[5]]);
        mix(3, 7, 11, 15, m[s[6]], m[s[7]]);
        mix(0, 5, 10, 15, m[s[8]], m[s[9]]);
        mix(1, 6, 11, 12, m[s[10]], m[s[11]]);
        mix(2, 7, 8, 13, m[s[12]], m[s[13]]);
        mix(3, 4, 9, 14, m[s[14]], m[s[15]]);
    }
    for (i, word) in state.iter_mut().enumerate() {
        *word ^= v[i] ^ v[i + 8];
    }
}

/// The digest as a little-endian number.
pub fn short(bytes: &[u8]) -> u64 {
    let mut state = IV;
    state[0] ^= PARAMETERS;
    let mut rest = bytes;
    let mut length = 0;
    // The last block is compressed apart, even when it is full.
    while rest.len() > BLOCK {
        length += BLOCK as u128;
        compress(&mut state, &rest[..BLOCK], length, false);
        rest = &rest[BLOCK..];
    }
    compress(&mut state, rest, length + rest.len() as u128, true);
    state[0]
}

#[cfg(test)]
mod tests {
    use super::short;

    #[test]
    fn known_answers() {
        // hashlib.blake2b(b'a' * length, digest_size=8), around the block boundaries.
        for (length, digest) in [
            (0, 0xb4b2797457a0a6e4),
            (1, 0x2f42665b399ef840),
            (7, 0xb3994ea787467f3e),
            (8, 0x3c37b4436a0287f3),
            (9, 0xed2af5598620b9ae),
            (127, 0x8af1f311bea9d603),
            (128, 0xda187e9cfe4366f0),
            (129, 0x99a2c5b05b5362e4),
            (255, 0x4ed5cfbbf2bcf235),
            (256, 0x8ba25e0afd3eb078),
            (257, 0x91eaf17720b629a8),
            (1000, 0xd821dbebb613d51f),
        ] {
            assert_eq!(short(&vec![b'a'; length]), digest, "{length}");
        }
        assert_eq!(short("美術館".as_bytes()), 0x682f67515a675905);
    }
}
