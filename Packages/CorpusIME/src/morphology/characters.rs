//! `char.bin`: the kinds of characters, and how unknown words are made of them.
//!
//! A count, that many names of 32 bytes, then 32 bits for each of U+0000 to
//! U+FFFE: which kinds it is of (18 bits), the kind its unknown words get (8),
//! how many characters they may have (4), whether a run of the kind is one word
//! (1), and whether they are offered beside words of the dictionary (1).
use super::{u32_at, MorphologyError, Result};

const NAME: usize = 32;
const POINTS: usize = 0xffff;
/// One bit for each kind.
const MOST_KINDS: usize = 18;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Character(u32);

impl Character {
    fn kinds(self) -> u32 {
        self.0 & 0x3ffff
    }
    pub fn shares_kind(self, other: Self) -> bool {
        self.kinds() & other.kinds() != 0
    }
    /// The kind of an unknown word that starts here.
    pub fn kind(self) -> usize {
        (self.0 >> 18 & 0xff) as usize
    }
    pub fn longest(self) -> usize {
        (self.0 >> 26 & 0xf) as usize
    }
    pub fn grouped(self) -> bool {
        self.0 >> 30 & 1 != 0
    }
    pub fn always(self) -> bool {
        self.0 >> 31 != 0
    }
}

pub struct Characters {
    names: Vec<String>,
    table: Vec<Character>,
}

impl Characters {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let corrupt = |what: &str| MorphologyError::Corrupt(format!("char.bin: {what}"));
        let count = u32_at(bytes, 0).ok_or_else(|| corrupt("cut short"))? as usize;
        if !(1..=MOST_KINDS).contains(&count) {
            return Err(corrupt("number of kinds"));
        }
        let start = 4 + count * NAME;
        if bytes.len() != start + POINTS * 4 {
            return Err(corrupt("size"));
        }
        let names = bytes[4..start]
            .chunks_exact(NAME)
            .map(|name| {
                let end = name.iter().position(|b| *b == 0).filter(|end| *end > 0);
                end.and_then(|end| std::str::from_utf8(&name[..end]).ok())
                    .map(str::to_owned)
                    .ok_or_else(|| corrupt("name of a kind"))
            })
            .collect::<Result<_>>()?;
        let table: Vec<_> = bytes[start..]
            .chunks_exact(4)
            .map(|c| Character(u32::from_le_bytes([c[0], c[1], c[2], c[3]])))
            .collect();
        if table
            .iter()
            .any(|c| c.kind() >= count || c.kinds() >> count != 0)
        {
            return Err(corrupt("unknown kind"));
        }
        Ok(Self { names, table })
    }

    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// Characters past U+FFFF are all taken for U+0000, as in MeCab. U+FFFF is
    /// one past its table, and gets no kind: MeCab reads zeros there.
    pub fn get(&self, c: char) -> Character {
        let point = if c as u32 > 0xffff { 0 } else { c as usize };
        self.table.get(point).copied().unwrap_or(Character(0))
    }

    /// What MeCab takes a space for: characters that share a kind with U+0020.
    pub fn space(&self) -> Character {
        self.get(' ')
    }
}
