//! What v2 is asked: `ConversionRequest`, made only through `new`, so that its
//! rules hold everywhere after it. Nothing here knows of the engine.
use super::V2Error;
use serde::Deserialize;
use std::time::{Duration, Instant};
use unicode_normalization::UnicodeNormalization;

/// The longest reading, in Unicode scalar values, as for v1.
pub const LONGEST_READING: usize = 256;
/// The most of the left context that is kept, nearest the caret first.
pub const LONGEST_CONTEXT: usize = 64;
/// The longest typed text, in scalar values: a few keys for each character.
pub const LONGEST_TYPED: usize = 4 * LONGEST_READING;
/// The most a v2 request may take before v1 answers it instead.
pub const LONGEST_TIMEOUT: Duration = Duration::from_secs(10);

/// How the conversion was asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Candidates shown while typing, without a key asking for them.
    #[default]
    Automatic,
    /// The conversion key.
    Manual,
    /// Text already written, converted again.
    Reconversion,
}

/// Whether what is typed may be used beyond this one answer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Privacy {
    #[default]
    Ordinary,
    /// A password field, or one that cannot be told from one.
    Protected,
    /// Private input chosen by the user.
    Private,
}

/// Optional fields of a request in the JSON protocol, beside those of v1.
/// v1 ignores them all; without them a request means what it meant before.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Fields {
    #[serde(default)]
    pub mode: Mode,
    /// Keys as typed, such as romaji, when the reading was made from them.
    #[serde(default)]
    pub typed: Option<String>,
    /// Text left of the input. Dropped for protected or private input.
    #[serde(default)]
    pub context: Option<String>,
    #[serde(default)]
    pub protected: bool,
    #[serde(default)]
    pub private: bool,
    /// The input session; context-dependent answers are kept apart per session.
    #[serde(default)]
    pub session: u64,
    /// The input is made up, so a debug trace may show it.
    #[serde(default)]
    pub synthetic: bool,
    /// Milliseconds v2 may take before v1 answers instead.
    #[serde(default)]
    pub timeout: Option<u64>,
}
impl Fields {
    pub fn privacy(&self) -> Privacy {
        if self.protected {
            Privacy::Protected
        } else if self.private {
            Privacy::Private
        } else {
            Privacy::Ordinary
        }
    }
}

/// What the request may spend.
#[derive(Clone, Copy, Debug)]
pub struct Budget {
    pub candidates: usize,
    pub deadline: Option<Instant>,
}
impl Budget {
    pub fn expired(&self) -> bool {
        self.deadline.is_some_and(|d| Instant::now() >= d)
    }
}

/// A conversion asked of v2.
#[derive(Clone, Debug)]
pub struct ConversionRequest {
    id: u64,
    session: u64,
    /// As given, for v1 behind the adapter, which normalizes it the same way.
    given: String,
    reading: String,
    typed: Option<String>,
    mode: Mode,
    privacy: Privacy,
    context: Option<String>,
    synthetic: bool,
    budget: Budget,
}

/// Where a cached answer may be used again. Context-free answers depend on the
/// reading and mode only; one that used the context belongs to its session.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CacheKey {
    adapter: u32,
    mode: Mode,
    reading: String,
    context: Option<(u64, String)>,
}

/// NFC, then katakana as hiragana: v1's normalization, which v2 keeps.
pub fn normalize_reading(text: &str) -> String {
    text.nfc()
        .map(|c| {
            if ('ァ'..='ヶ').contains(&c) {
                char::from_u32(c as u32 - 96).unwrap()
            } else {
                c
            }
        })
        .collect()
}
/// The current line left of the caret, NFC, at most `LONGEST_CONTEXT` long.
/// A line break or other control character ends what is used.
fn usable_context(text: &str) -> Option<String> {
    let text: String = text.nfc().collect();
    let line = text.rsplit(|c: char| c.is_control()).next().unwrap_or("");
    let count = line.chars().count();
    let kept: String = line
        .chars()
        .skip(count.saturating_sub(LONGEST_CONTEXT))
        .collect();
    (!kept.trim().is_empty()).then_some(kept)
}

impl ConversionRequest {
    pub fn new(id: u64, reading: &str, limit: usize, fields: &Fields) -> Result<Self, V2Error> {
        if !(1..=100).contains(&limit) {
            return Err(V2Error::Invalid("limit"));
        }
        let normalized = normalize_reading(reading);
        let length = normalized.chars().count();
        if length == 0 || length > LONGEST_READING || normalized.chars().any(char::is_control) {
            return Err(V2Error::Invalid("reading"));
        }
        let typed = match &fields.typed {
            Some(t) if t.chars().count() > LONGEST_TYPED || t.chars().any(char::is_control) => {
                return Err(V2Error::Invalid("typed"))
            }
            Some(t) if !t.is_empty() => Some(t.clone()),
            _ => None,
        };
        let privacy = fields.privacy();
        // Never kept, not even for a moment, where it must not be used.
        let context = match privacy {
            Privacy::Ordinary => fields.context.as_deref().and_then(usable_context),
            Privacy::Protected | Privacy::Private => None,
        };
        let timeout = match fields.timeout {
            Some(ms) if Duration::from_millis(ms) > LONGEST_TIMEOUT => {
                return Err(V2Error::Invalid("timeout"))
            }
            other => other.map(Duration::from_millis),
        };
        Ok(Self {
            id,
            session: fields.session,
            given: reading.to_string(),
            reading: normalized,
            typed,
            mode: fields.mode,
            privacy,
            context,
            synthetic: fields.synthetic,
            budget: Budget {
                candidates: limit,
                deadline: timeout.map(|t| Instant::now() + t),
            },
        })
    }
    pub fn id(&self) -> u64 {
        self.id
    }
    pub fn given(&self) -> &str {
        &self.given
    }
    /// The normalized reading. Spans count its Unicode scalar values.
    pub fn reading(&self) -> &str {
        &self.reading
    }
    pub fn typed(&self) -> Option<&str> {
        self.typed.as_deref()
    }
    pub fn mode(&self) -> Mode {
        self.mode
    }
    pub fn privacy(&self) -> Privacy {
        self.privacy
    }
    /// Always `None` for protected or private input.
    pub fn context(&self) -> Option<&str> {
        self.context.as_deref()
    }
    pub fn budget(&self) -> &Budget {
        &self.budget
    }
    /// A debug trace shows the input, so only made-up, unprotected input has one.
    pub fn may_trace(&self) -> bool {
        self.synthetic && self.privacy == Privacy::Ordinary
    }
    /// Protected and private answers are not cached at all.
    pub fn cache_key(&self) -> Option<CacheKey> {
        (self.privacy == Privacy::Ordinary).then(|| CacheKey {
            adapter: super::ADAPTER_VERSION,
            mode: self.mode,
            reading: self.reading.clone(),
            context: self.context.clone().map(|c| (self.session, c)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(json: &str) -> Fields {
        serde_json::from_str(json).unwrap()
    }
    #[test]
    fn the_reading_is_normalized_as_v1_does() {
        for text in ["カンジ", "か\u{3099}", "ｶﾞ", "ヴァ", "ㇷ゚", "abc", "ヷ"] {
            let request = ConversionRequest::new(0, text, 10, &Fields::default()).unwrap();
            assert_eq!(request.reading(), crate::normalize(text), "{text}");
            assert_eq!(request.given(), text);
        }
        assert_eq!(normalize_reading("カ\u{3099}"), "が");
    }
    #[test]
    fn invalid_requests_are_refused() {
        let none = Fields::default();
        for (reading, limit) in [("", 10), ("あ\0", 10), ("あ", 0), ("あ", 101)] {
            assert!(ConversionRequest::new(0, reading, limit, &none).is_err());
        }
        assert!(ConversionRequest::new(0, &"あ".repeat(256), 1, &none).is_ok());
        assert!(ConversionRequest::new(0, &"あ".repeat(257), 1, &none).is_err());
        let typed = fields(r#"{"typed":"a\nb"}"#);
        assert!(ConversionRequest::new(0, "あ", 1, &typed).is_err());
        let slow = fields(r#"{"timeout":10001}"#);
        assert!(ConversionRequest::new(0, "あ", 1, &slow).is_err());
    }
    #[test]
    fn protected_and_private_input_has_no_context() {
        for json in [
            r#"{"context":"きのうは","protected":true}"#,
            r#"{"context":"きのうは","private":true}"#,
            r#"{"context":"きのうは","protected":true,"private":true}"#,
        ] {
            let request = ConversionRequest::new(1, "あめ", 5, &fields(json)).unwrap();
            assert_eq!(request.context(), None, "{json}");
            assert_ne!(request.privacy(), Privacy::Ordinary);
            assert!(request.cache_key().is_none());
            assert!(!request.may_trace());
        }
        let ordinary = fields(r#"{"context":"きのうは"}"#);
        let request = ConversionRequest::new(1, "あめ", 5, &ordinary).unwrap();
        assert_eq!(request.context(), Some("きのうは"));
    }
    #[test]
    fn only_the_current_line_near_the_caret_is_context() {
        let long = format!("{}おわり", "あ".repeat(100));
        let request =
            ConversionRequest::new(0, "あ", 1, &fields(&format!(r#"{{"context":"{long}"}}"#)))
                .unwrap();
        let context = request.context().unwrap();
        assert_eq!(context.chars().count(), LONGEST_CONTEXT);
        assert!(context.ends_with("おわり"));
        let lines = fields(r#"{"context":"まえのぎょう\nいまの"}"#);
        let request = ConversionRequest::new(0, "あ", 1, &lines).unwrap();
        assert_eq!(request.context(), Some("いまの"));
        let blank = fields(r#"{"context":"まえ\n  "}"#);
        let request = ConversionRequest::new(0, "あ", 1, &blank).unwrap();
        assert_eq!(request.context(), None);
    }
    #[test]
    fn cache_keys_keep_context_and_sessions_apart() {
        let key = |json: &str| {
            ConversionRequest::new(0, "あめ", 5, &fields(json))
                .unwrap()
                .cache_key()
        };
        // Without context the session does not matter.
        assert_eq!(key(r#"{"session":1}"#), key(r#"{"session":2}"#));
        assert_eq!(key("{}"), key(r#"{"typed":"ame"}"#));
        // With context it does, and so does the context itself.
        let a = key(r#"{"session":1,"context":"そらから"}"#);
        assert_ne!(a, key(r#"{"session":2,"context":"そらから"}"#));
        assert_ne!(a, key(r#"{"session":1,"context":"うみから"}"#));
        assert_ne!(a, key(r#"{"session":1}"#));
        assert_ne!(key("{}"), key(r#"{"mode":"manual"}"#));
        assert!(key(r#"{"mode":"reconversion"}"#).is_some());
    }
    #[test]
    fn traces_need_made_up_input() {
        let request = ConversionRequest::new(0, "あ", 1, &Fields::default()).unwrap();
        assert!(!request.may_trace());
        let request = ConversionRequest::new(0, "あ", 1, &fields(r#"{"synthetic":true}"#)).unwrap();
        assert!(request.may_trace());
    }
    #[test]
    fn the_budget_runs_out() {
        let request = ConversionRequest::new(0, "あ", 3, &fields(r#"{"timeout":0}"#)).unwrap();
        assert!(request.budget().expired());
        assert_eq!(request.budget().candidates, 3);
        let request = ConversionRequest::new(0, "あ", 3, &Fields::default()).unwrap();
        assert!(!request.budget().expired());
        assert!(serde_json::from_str::<Fields>(r#"{"mode":"later"}"#).is_err());
    }
}
