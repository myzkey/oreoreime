//! Makes Data/postal-codes.tsv: a postal code, then its addresses, sorted by code.
//!
//! The input is utf_ken_all.zip of Japan Post, which is replaced every month. To
//! update, download it from the URL in Data/sources.lock.json and run
//!
//!   cargo xtask generate-postal-codes --archive utf_ken_all.zip --update-lock
//!
//! Without --update-lock the archive has to be the one that the lock names.
use crate::failure::{Failure, Result};
use crate::options::Options;
use crate::{csv, files, json, zip};
use regex::Regex;
use serde_json::json;
use std::collections::BTreeMap;
use std::path::Path;

const LOCK: &str = "Data/sources.lock.json";
const OUTPUT: &str = "Data/postal-codes.tsv";
const ENTRY: &str = "utf_ken_all.csv";

pub fn run(root: &Path, arguments: &[String]) -> Result<()> {
    let options = Options::parse(arguments, &["--archive"], &["--update-lock"], 0)?;
    let archive = options.value("--archive");
    let archive = Path::new(archive.ok_or_else(|| Failure::usage("--archive is needed"))?);
    let update = options.has("--update-lock");
    let mut lock = json::read(&root.join(LOCK))?;
    let digest = files::sha256(archive)?;
    if update {
        let data = files::read_bytes(archive)?;
        let source = &mut lock["postal_codes"];
        source["sha256"] = json!(digest);
        source["bytes"] = json!(data.len());
        source["revision"] = json!(zip::day(&data, ENTRY)?);
    } else if lock["postal_codes"]["sha256"] != digest.as_str() {
        let name = archive.display();
        return Err(format!(
            "{name}: not the archive in {LOCK}; pass --update-lock to accept a newer one"
        )
        .into());
    }
    let text = String::from_utf8(zip::read(archive, ENTRY)?)
        .map_err(|_| format!("{ENTRY} is not UTF-8"))?;
    let result = table(&csv::rows(text.strip_prefix('\u{feff}').unwrap_or(&text))?)?;
    let count = result.lines().count();
    if count < 100_000 {
        return Err("Too few postal codes; the format may have changed".into());
    }
    files::write(&root.join(OUTPUT), &result)?;
    if update {
        files::write(&root.join(LOCK), json::indented(&lock, 2))?;
    }
    println!("{OUTPUT}: {count} codes, {} bytes", result.len());
    Ok(())
}

struct Towns {
    floor: Regex,
    area: Regex,
}

impl Towns {
    fn new() -> Self {
        let pattern = |text: &str| Regex::new(text).expect("a valid pattern");
        Self {
            floor: pattern("^([^（]+)(?:（([^（）]*棟)）)?（([０-９]+階)）$"),
            area: pattern("(?:第)?[０-９]+地割.*"),
        }
    }

    /// The names to write after the city; notes about the area are not names.
    fn names(&self, name: &str, city: &str) -> Vec<String> {
        // 「以下に掲載がない場合」「○○の次に番地がくる場合」
        if name.contains("場合") {
            return vec![String::new()];
        }
        // 「利島村一円」 is all of the village, but 「一円」 in Taga is a town.
        let whole = name.strip_suffix("一円").filter(|rest| !rest.is_empty());
        if whole.is_some_and(|rest| city.ends_with(rest)) {
            return vec![String::new()];
        }
        if let Some(floor) = self.floor.captures(name) {
            let parts = floor.iter().skip(1).flatten().map(|part| part.as_str());
            return vec![digits(&parts.collect::<String>())];
        }
        let name = name.split('（').next().unwrap_or_default();
        let several = name.contains(['〜', '、']);
        name.split('、')
            .map(|part| {
                // 「左草１地割〜左草６地割」 and lists of them share only the name.
                if several && part.contains("地割") {
                    digits(&self.area.replace(part, ""))
                } else {
                    digits(part)
                }
            })
            .collect()
    }
}

fn digits(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '０'..='９' => char::from_u32(u32::from(c) - 0xfee0).unwrap_or(c),
            _ => c,
        })
        .collect()
}

fn table(rows: &[Vec<String>]) -> Result<String> {
    let towns = Towns::new();
    // The addresses of each code in the published order, with their towns.
    let mut addresses: BTreeMap<&str, Vec<(String, String)>> = BTreeMap::new();
    for row in rows {
        let [_, _, code, _, _, _, prefecture, city, town, ..] = &row[..] else {
            return Err(format!("Too few fields: {row:?}").into());
        };
        if code.len() != 7 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(format!("Unexpected postal code: {code:?}").into());
        }
        let found = addresses.entry(code).or_default();
        for name in towns.names(town, city) {
            let address = format!("{prefecture}{city}{name}");
            match found.iter_mut().find(|(known, _)| *known == address) {
                Some((_, town)) => *town = name,
                None => found.push((address, name)),
            }
        }
    }
    let mut lines = String::new();
    for (code, found) in addresses {
        lines += code;
        for (address, town) in &found {
            // A bare city is of no use beside its own towns.
            let has_towns = |(other, town): &(String, String)| {
                !town.is_empty() && other.strip_suffix(town.as_str()) == Some(address)
            };
            if town.is_empty() && found.iter().any(has_towns) {
                continue;
            }
            lines.push('\t');
            lines += address;
        }
        lines.push('\n');
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_about_the_area_are_not_names() {
        let towns = Towns::new();
        for (name, city, expected) in [
            ("以下に掲載がない場合", "札幌市", &[""][..]),
            ("利島村一円", "利島村", &[""]),
            ("一円", "犬上郡多賀町", &["一円"]),
            ("旭ケ丘（１〜３丁目）", "札幌市", &["旭ケ丘"]),
            ("ビル（１０階）", "新宿区", &["ビル10階"]),
            ("ビル（Ａ棟）（１階）", "新宿区", &["ビルＡ棟1階"]),
            ("左草１地割〜左草６地割", "町", &["左草"]),
            ("第１地割、泉第２地割", "町", &["", "泉"]),
            ("種市第１地割", "町", &["種市第1地割"]),
            ("甲、乙", "町", &["甲", "乙"]),
        ] {
            assert_eq!(towns.names(name, city), expected, "{name}");
        }
    }

    #[test]
    fn addresses_are_sorted_by_code_without_repeats() {
        let row = |code: &str, town: &str| -> Vec<String> {
            ["", "", code, "", "", "", "県", "市", town, "0"]
                .map(String::from)
                .into()
        };
        let rows = [
            row("2000000", "乙"),
            row("1000000", "以下に掲載がない場合"),
            row("2000000", "以下に掲載がない場合"),
            row("2000000", "甲（１）"),
            row("2000000", "乙（２）"),
        ];
        assert_eq!(
            table(&rows).unwrap(),
            "1000000\t県市\n2000000\t県市乙\t県市甲\n"
        );
        assert!(table(&[row("200000", "a")]).is_err());
        assert!(table(&[row("２000000", "a")]).is_err());
        assert!(table(&[vec!["1".into()]]).is_err());
    }
}
