//! The running text of a MediaWiki dump (`pages-articles.xml`). Only as much of the
//! markup as is needed to know which sentences are whole: what is taken out of the
//! middle of a sentence leaves `HOLE`, and that sentence is not used.
use crate::error::{refused, Result};

pub const HOLE: char = '\u{fffc}';

pub struct Page {
    pub id: String,
    pub text: String,
    /// The year that the header of the page gives (`| year = 1950`), if it gives one.
    pub year: Option<u32>,
}

fn between<'a>(text: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let start = text.find(open)? + open.len();
    Some(&text[start..start + text[start..].find(close)?])
}

fn unescaped(text: &str) -> String {
    let mut text = text
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"");
    text = text.replace("&amp;", "&");
    // The wiki's own entities, which were escaped once more.
    text.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

/// The articles: pages of the first namespace that lead nowhere else.
pub fn pages(dump: &str) -> Result<Vec<Page>> {
    let mut found = Vec::new();
    for part in dump.split("<page>").skip(1) {
        let Some(page) = part.split("</page>").next() else {
            continue;
        };
        if between(page, "<ns>", "</ns>") != Some("0") || page.contains("<redirect ") {
            continue;
        }
        let Some(id) = between(page, "<id>", "</id>") else {
            return refused("a page of the dump has no number");
        };
        let Some(start) = page
            .find("<text")
            .and_then(|at| Some(at + page[at..].find('>')? + 1))
        else {
            continue;
        };
        let text = unescaped(page[start..].split("</text>").next().unwrap_or_default());
        found.push(Page {
            id: id.to_owned(),
            year: year(&text),
            text: plain(&text),
        });
    }
    if found.is_empty() {
        return refused("no articles in the dump");
    }
    Ok(found)
}

/// The first `| year = NNNN` (or `| 年 = NNNN`) of a page: of its header, where there is one.
fn year(text: &str) -> Option<u32> {
    text.split('|').skip(1).find_map(|part| {
        let part = part.trim_start();
        let english = part.get(..4).filter(|key| key.eq_ignore_ascii_case("year"));
        let key = english.or_else(|| part.get(..3).filter(|key| *key == "年"))?;
        let value = part[key.len()..]
            .trim_start()
            .strip_prefix('=')?
            .trim_start();
        let digits: String = value.chars().take_while(char::is_ascii_digit).collect();
        (3..=4)
            .contains(&digits.len())
            .then(|| digits.parse().ok())
            .flatten()
    })
}

/// Takes out everything from `open` to the `close` that belongs to it.
fn without(text: &str, open: &str, close: &str) -> String {
    let (mut kept, mut rest, mut depth) = (String::new(), text, 0usize);
    loop {
        let (start, end) = (rest.find(open), rest.find(close));
        match (start, end) {
            (Some(at), other) if other.is_none_or(|end| at < end) => {
                if depth == 0 {
                    kept.push_str(&rest[..at]);
                    kept.push(HOLE);
                }
                depth += 1;
                rest = &rest[at + open.len()..];
            }
            (_, Some(at)) => {
                if depth == 0 {
                    kept.push_str(&rest[..at + close.len()]);
                }
                depth = depth.saturating_sub(1);
                rest = &rest[at + close.len()..];
            }
            _ => {
                if depth == 0 {
                    kept.push_str(rest);
                }
                return kept;
            }
        }
    }
}

/// Notes stand after what they are about, so a sentence is whole without them.
fn without_notes(text: &str) -> String {
    let (mut kept, mut rest) = (String::new(), text);
    while let Some(at) = rest.find("<ref") {
        kept.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest.find('>').map_or(rest.len(), |end| end + 1);
        let end = if rest[..end].ends_with("/>") {
            end
        } else {
            rest.find("</ref>")
                .map_or(rest.len(), |end| end + "</ref>".len())
        };
        rest = &rest[end..];
    }
    kept + rest
}

fn links(line: &str) -> String {
    let (mut kept, mut rest) = (String::new(), line);
    while let Some(at) = rest.find("[[") {
        kept.push_str(&rest[..at]);
        rest = &rest[at + 2..];
        let Some(end) = rest.find("]]") else {
            kept.push(HOLE);
            return kept;
        };
        let link = &rest[..end];
        rest = &rest[end + 2..];
        let shown = link.rsplit('|').next().unwrap_or(link);
        // [[File:...]], [[Category:...]] and links to other wikis.
        if link.contains("[[") || (link.contains(':') && !link.contains('|')) || shown.is_empty() {
            kept.push(HOLE);
        } else {
            kept.push_str(shown);
        }
    }
    kept + rest
}

pub fn plain(text: &str) -> String {
    let mut text = without(text, "<!--", "-->");
    text = without_notes(&text.replace(HOLE, ""));
    text = without(&text, "{{", "}}");
    text = without(&text, "{|", "|}");
    let lines = text.lines().map(str::trim).filter(|line| {
        !line.is_empty() && !line.starts_with(['=', '*', '#', ':', ';', '|', '!', '<', '{', '_'])
    });
    let lines = lines.map(|line| {
        // Inner links first: a picture may hold them in what is said below it.
        links(line).replace("'''", "").replace("''", "")
    });
    lines.collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_running_text_of_articles_is_left() {
        let page = |ns: &str, text: &str| {
            format!("<page><title>t</title><ns>{ns}</ns><id>7</id><text xml:space=\"preserve\">{text}</text></page>")
        };
        let body = "{{日付|2026}}\n== 見出し ==\n'''[[東京都|東京]]'''は[[首都]]です。&lt;ref&gt;本&lt;/ref&gt;次の文{{要出典}}です。\n* 項目\n[[ファイル:a.jpg|説明]]";
        let dump = page("1", "会話。") + &page("0", body);
        let found = pages(&dump).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, "7");
        assert!(
            found[0]
                .text
                .contains("東京は首都です。次の文\u{fffc}です。"),
            "{}",
            found[0].text
        );
        assert!(!found[0].text.contains("見出し") && !found[0].text.contains("項目"));
    }

    #[test]
    fn the_year_is_read_from_the_header() {
        assert_eq!(
            year("{{header\n | title = 法\n | year = 1951\n}}本文"),
            Some(1951)
        );
        assert_eq!(year("{{Header|title=詩|年=1890年|notes=}}"), Some(1890));
        assert_eq!(year("{{header|years=x|year = |title=a}}"), None);
        assert_eq!(year("本文だけ"), None);
    }

    #[test]
    fn a_dump_without_articles_is_refused() {
        assert!(pages("<mediawiki></mediawiki>").is_err());
    }
}
