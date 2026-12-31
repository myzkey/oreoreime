//! Reads one text column of a Parquet file: as much of the format as the archived
//! training text needs (flat columns, Snappy, plain and dictionary pages), and an
//! error for everything else. The file is pinned by its hash, but no length in it is
//! trusted.
use crate::error::{Error, Result};
use std::collections::HashMap;

const DEEPEST: usize = 16;
/// The largest page that is unpacked.
const LARGEST: usize = 1 << 28;

fn wrong(what: &str) -> Error {
    Error::Refused(format!("not a Parquet file that can be read: {what}"))
}

struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        let (now, rest) = self
            .0
            .split_at_checked(count)
            .ok_or_else(|| wrong("cut off"))?;
        self.0 = rest;
        Ok(now)
    }

    fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<usize> {
        let four = self.take(4)?;
        Ok(u32::from_le_bytes([four[0], four[1], four[2], four[3]]) as usize)
    }

    fn varint(&mut self) -> Result<u64> {
        let mut value = 0;
        for shift in (0..64).step_by(7) {
            let byte = self.byte()?;
            value |= u64::from(byte & 0x7f) << shift;
            if byte < 0x80 {
                return Ok(value);
            }
        }
        Err(wrong("a number that is too long"))
    }

    fn size(&mut self) -> Result<usize> {
        usize::try_from(self.varint()?).map_err(|_| wrong("a size"))
    }
}

/// A value of the compact protocol of Thrift, in which Parquet describes itself.
enum Thrift<'a> {
    Int(i64),
    Bytes(&'a [u8]),
    List(Vec<Thrift<'a>>),
    Struct(HashMap<i64, Thrift<'a>>),
    Other,
}

impl<'a> Thrift<'a> {
    fn structure(from: &mut Bytes<'a>, depth: usize) -> Result<Self> {
        let (mut fields, mut last) = (HashMap::new(), 0);
        loop {
            let head = from.byte()?;
            if head == 0 {
                return Ok(Self::Struct(fields));
            }
            last = match head >> 4 {
                0 => zigzag(from.varint()?),
                step => last + i64::from(step),
            };
            let value = match head & 15 {
                1 | 2 => Self::Other,
                kind => Self::value(from, kind, depth + 1)?,
            };
            fields.insert(last, value);
        }
    }

    fn value(from: &mut Bytes<'a>, kind: u8, depth: usize) -> Result<Self> {
        if depth > DEEPEST {
            return Err(wrong("too deep"));
        }
        Ok(match kind {
            // Truths in a list, and single bytes.
            1..=3 => {
                from.byte()?;
                Self::Other
            }
            4..=6 => Self::Int(zigzag(from.varint()?)),
            7 => {
                from.take(8)?;
                Self::Other
            }
            8 => {
                let size = from.size()?;
                Self::Bytes(from.take(size)?)
            }
            9 | 10 => {
                let head = from.byte()?;
                let count = match head >> 4 {
                    15 => from.size()?,
                    few => usize::from(few),
                };
                // Every value takes a byte at least.
                if count > from.0.len() {
                    return Err(wrong("a list that is too long"));
                }
                let mut all = Vec::new();
                for _ in 0..count {
                    all.push(Self::value(from, head & 15, depth + 1)?);
                }
                Self::List(all)
            }
            12 => Self::structure(from, depth)?,
            _ => return Err(wrong("a kind of value")),
        })
    }

    fn field(&self, id: i64) -> Result<&Self> {
        match self {
            Self::Struct(fields) => fields.get(&id).ok_or_else(|| wrong("a field is missing")),
            _ => Err(wrong("not a structure")),
        }
    }

    fn list(&self, id: i64) -> Result<&[Self]> {
        match self.field(id)? {
            Self::List(all) => Ok(all),
            _ => Err(wrong("not a list")),
        }
    }

    fn int(&self, id: i64) -> Result<usize> {
        match self.field(id)? {
            Self::Int(value) => usize::try_from(*value).map_err(|_| wrong("below zero")),
            _ => Err(wrong("not a number")),
        }
    }
}

fn zigzag(value: u64) -> i64 {
    (value >> 1) as i64 ^ -((value & 1) as i64)
}

fn unsnap(packed: &[u8], size: usize) -> Result<Vec<u8>> {
    let mut from = Bytes(packed);
    if from.size()? != size || size > LARGEST {
        return Err(wrong("a page of another size"));
    }
    let mut out: Vec<u8> = Vec::with_capacity(size);
    while !from.0.is_empty() {
        let tag = usize::from(from.byte()?);
        let mut number = |bytes: usize| -> Result<usize> {
            let all = from.take(bytes)?;
            Ok(all
                .iter()
                .rev()
                .fold(0, |sum, &byte| sum << 8 | usize::from(byte)))
        };
        let (length, back) = match tag & 3 {
            0 => {
                let length = match tag >> 2 {
                    short @ 0..=59 => short,
                    long => number(long - 59)?,
                } + 1;
                out.extend_from_slice(from.take(length)?);
                continue;
            }
            1 => ((tag >> 2 & 7) + 4, (tag >> 5) << 8 | number(1)?),
            2 => ((tag >> 2) + 1, number(2)?),
            _ => ((tag >> 2) + 1, number(4)?),
        };
        if back == 0 || back > out.len() || out.len() + length > size {
            return Err(wrong("a copy from nowhere"));
        }
        // What is copied may overlap what is written.
        for at in out.len() - back..out.len() - back + length {
            out.push(out[at]);
        }
    }
    if out.len() != size {
        return Err(wrong("a page of another size"));
    }
    Ok(out)
}

/// `count` small numbers, as runs of one or packed in bits.
fn runs(mut from: Bytes, width: usize, count: usize) -> Result<Vec<usize>> {
    if width > 24 {
        return Err(wrong("numbers that are too wide"));
    }
    if count > 1 << 24 {
        return Err(wrong("a page of too many values"));
    }
    let mut found = Vec::new();
    while found.len() < count {
        let head = from.size()?;
        let left = count - found.len();
        if head & 1 == 0 {
            let value = from
                .take(width.div_ceil(8))?
                .iter()
                .rev()
                .fold(0, |sum, &byte| sum << 8 | usize::from(byte));
            if head == 0 {
                return Err(wrong("an empty run"));
            }
            found.extend(std::iter::repeat_n(value, (head >> 1).min(left)));
            continue;
        }
        let bytes = (head >> 1)
            .checked_mul(width)
            .ok_or_else(|| wrong("a size"))?;
        let packed = from.take(bytes)?;
        let bit = |at: usize| usize::from(packed[at / 8] >> (at % 8) & 1);
        let all = (head >> 1).saturating_mul(8).min(left);
        found.extend((0..all).map(|n| (0..width).fold(0, |sum, b| sum | bit(n * width + b) << b)));
        if head == 1 {
            return Err(wrong("an empty run"));
        }
    }
    Ok(found)
}

fn plain<'p>(from: &mut Bytes<'p>, count: usize) -> Result<Vec<&'p str>> {
    let mut found = Vec::new();
    for _ in 0..count {
        let size = from.u32()?;
        found.push(std::str::from_utf8(from.take(size)?).map_err(|_| wrong("not UTF-8"))?);
    }
    Ok(found)
}

/// Gives every value of the column to `see`, and says how many rows there are.
pub fn column(file: &[u8], name: &str, see: &mut dyn FnMut(&str)) -> Result<usize> {
    let end = file.len();
    if end < 12 || !file.starts_with(b"PAR1") || !file.ends_with(b"PAR1") {
        return Err(wrong("no mark at its ends"));
    }
    let size = Bytes(&file[end - 8..]).u32()?;
    let start = (end - 8)
        .checked_sub(size)
        .ok_or_else(|| wrong("cut off"))?;
    let about = Thrift::structure(&mut Bytes(&file[start..end - 8]), 0)?;
    // The root, and then the columns: text that may be missing, and nothing nested.
    let columns = about.list(2)?.get(1..).unwrap_or_default();
    let place = columns
        .iter()
        .position(|one| matches!(one.field(4), Ok(Thrift::Bytes(n)) if *n == name.as_bytes()))
        .ok_or_else(|| wrong("no such column"))?;
    if columns.iter().any(|c| c.field(5).is_ok())
        || (columns[place].int(1)?, columns[place].int(3)?) != (6, 1)
    {
        return Err(wrong("not a flat column of text"));
    }
    let mut rows = 0;
    for group in about.list(4)? {
        let chunk = group.list(1)?.get(place);
        let chunk = chunk.ok_or_else(|| wrong("a missing column"))?.field(3)?;
        if chunk.int(4)? != 1 {
            return Err(wrong("not packed with Snappy"));
        }
        let first = chunk.int(9)?;
        let first = chunk.int(11).unwrap_or(first).min(first);
        let mut from = Bytes(file.get(first..).ok_or_else(|| wrong("cut off"))?);
        let (count, mut seen) = (chunk.int(5)?, 0);
        let mut words: Vec<String> = Vec::new();
        while seen < count {
            let head = Thrift::structure(&mut from, 0)?;
            let page = unsnap(from.take(head.int(3)?)?, head.int(2)?)?;
            let mut page = Bytes(&page);
            match head.int(1)? {
                2 => {
                    let all = plain(&mut page, head.field(7)?.int(1)?)?;
                    words = all.into_iter().map(str::to_owned).collect();
                }
                0 => {
                    let (values, encoding) = (head.field(5)?.int(1)?, head.field(5)?.int(2)?);
                    if values == 0 || values > count - seen {
                        return Err(wrong("a page of another size"));
                    }
                    let size = page.u32()?;
                    let levels = runs(Bytes(page.take(size)?), 1, values)?;
                    let there = levels.iter().sum();
                    match encoding {
                        0 => plain(&mut page, there)?.into_iter().for_each(&mut *see),
                        2 | 8 => {
                            let width = usize::from(page.byte()?);
                            for at in runs(page, width, there)? {
                                see(words.get(at).ok_or_else(|| wrong("no such word"))?);
                            }
                        }
                        _ => return Err(wrong("a way of writing values")),
                    }
                    seen += values;
                }
                _ => return Err(wrong("a kind of page")),
            }
        }
        rows += count;
    }
    if rows != about.int(3)? {
        return Err(wrong("rows are missing"));
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two pages of the column `text`: the dictionary 雨, 雪, and 雪, nothing, 雨.
    fn file() -> Vec<u8> {
        let pack = |raw: &[u8]| [&[raw.len() as u8, (raw.len() as u8 - 1) << 2], raw].concat();
        let words = [
            &[3, 0, 0, 0],
            "雨".as_bytes(),
            &[3, 0, 0, 0],
            "雪".as_bytes(),
        ]
        .concat();
        // Levels 1 0 1 in bits; then the width 1, and the places 1 0 in bits.
        let places = [2, 0, 0, 0, 3, 0b101, 1, 3, 0b01];
        let page = |kind: u8, raw: &[u8], about: &[u8]| {
            let packed = pack(raw);
            let sizes = [0x15, raw.len() as u8 * 2, 0x15, packed.len() as u8 * 2];
            [&[0x15, kind * 2][..], &sizes, about, &[0], &packed].concat()
        };
        let mut file = b"PAR1".to_vec();
        file.extend(page(2, &words, &[0x4c, 0x15, 4, 0x15, 0, 0]));
        let data = file.len() as u8;
        file.extend(page(
            0,
            &places,
            &[0x2c, 0x15, 6, 0x15, 16, 0x15, 6, 0x15, 6, 0],
        ));
        let mut about = vec![0x15, 2, 0x19, 0x2c];
        about.extend([0x48, 1, b's', 0x15, 2, 0]);
        about.extend([0x15, 12, 0x25, 2, 0x18, 4]);
        about.extend(b"text\0");
        about.extend([0x16, 6, 0x19, 0x1c, 0x19, 0x1c, 0x3c]);
        // Snappy, three values, and where the two pages are.
        about.extend([0x45, 2, 0x16, 6, 0x46, data * 2, 0x26, 8, 0, 0, 0, 0]);
        file.extend(&about);
        file.extend((about.len() as u32).to_le_bytes());
        file.extend(b"PAR1");
        file
    }

    fn read(file: &[u8]) -> Result<Vec<String>> {
        let mut found = Vec::new();
        column(file, "text", &mut |text| found.push(text.to_owned()))?;
        Ok(found)
    }

    #[test]
    fn a_column_is_read() {
        let file = file();
        assert_eq!(read(&file).unwrap(), ["雪", "雨"]);
        assert!(column(&file, "title", &mut |_| {}).is_err());
    }

    #[test]
    fn a_damaged_file_is_an_error_and_no_crash() {
        let whole = file();
        for at in 0..whole.len() {
            assert!(read(&whole[..at]).is_err());
            for value in [0, 1, 0x7f, 0xff] {
                let mut damaged = whole.clone();
                damaged[at] = value;
                let _ = read(&damaged);
            }
        }
    }

    #[test]
    fn copies_may_overlap() {
        // ab, and then five letters from two back.
        let packed = [7, 1 << 2, b'a', b'b', 1 << 2 | 1, 2];
        assert_eq!(unsnap(&packed, 7).unwrap(), b"abababa");
        assert!(unsnap(&[7, 1 << 2, b'a', b'b', 1 << 2 | 1, 3], 7).is_err());
    }
}
