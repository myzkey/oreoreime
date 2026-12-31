//! Talks to Tools/QualityProbe, which puts input through the parts of the app. See
//! docs/quality-probe.md.
use crate::{
    candidate::{self, checked, choice, number, MODES, STAGES},
    child::{Lines, Silence},
    error::{unusable, Error, Result},
    value::{float, Value},
};
use std::{
    collections::HashSet,
    ffi::OsString,
    path::Path,
    process::Command,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

const PROTOCOL: i64 = 1;
pub const BINARY: &str = ".build/release/QualityProbe";
pub const ENGINE: &str = "build/engine/EngineRuntime.json";

/// What is typed: a reading, or the keys one by one.
pub enum Typed<'a> {
    Reading(&'a str),
    Keys(&'a str),
}

/// What answers for an input: the probe, or something made up in tests.
pub trait Answers {
    fn ask(&mut self, id: &str, typed: Typed, modes: &[&str], limit: i64) -> Result<Value>;
}

pub struct Setting<'a> {
    pub timeout: f64,
    /// Answers that were recorded, instead of an engine.
    pub recorded: Option<&'a Path>,
    /// Which engine; without it the one that is built.
    pub engine: Option<&'a Path>,
    /// Set by somebody else when no answer is waited for any more.
    pub stop: Arc<AtomicBool>,
}

impl Default for Setting<'_> {
    fn default() -> Self {
        Self {
            timeout: 60.0,
            recorded: None,
            engine: None,
            stop: Arc::default(),
        }
    }
}

/// One process for any number of inputs. After a failure it is gone: make a new one,
/// so that no late answer is taken for another input's.
pub struct Probe {
    lines: Lines,
    timeout: f64,
    stop: Arc<AtomicBool>,
    pub greeting: Value,
}

impl Probe {
    pub fn start(root: &Path, setting: Setting) -> Result<Self> {
        let binary = root.join(BINARY);
        let own = root.join(ENGINE);
        let engine = setting.engine.unwrap_or(&own);
        if !binary.is_file() {
            return unusable(format!(
                "{}: not built; run \"swift build -c release --product QualityProbe\"",
                binary.display()
            ));
        }
        if setting.recorded.is_none() && !engine.is_file() {
            return unusable(format!("{}: no engine is configured", engine.display()));
        }
        // An answer of the engine that takes too long is noted as such by the probe.
        let patience = float((setting.timeout / 3.0).max(1.0));
        let mut words: Vec<OsString> = vec![
            binary.into(),
            "--data".into(),
            root.join("Data").into(),
            "--timeout".into(),
            patience.into(),
        ];
        if let Some(recorded) = setting.recorded {
            words.extend(["--recorded".into(), recorded.into()]);
        }
        Self::with(&words, engine, setting.timeout, setting.stop)
    }

    pub fn with(
        words: &[OsString],
        engine: &Path,
        timeout: f64,
        stop: Arc<AtomicBool>,
    ) -> Result<Self> {
        let mut command = Command::new(&words[0]);
        command
            .args(&words[1..])
            .env("OREOREIME_ENGINE_CONFIG", engine);
        let mut probe = Self {
            lines: Lines::start(&mut command)
                .map_err(|e| Error::Unusable(format!("the probe did not start: {e}")))?,
            timeout,
            stop,
            greeting: Value::Null,
        };
        probe.greeting = probe.next()?;
        let spoken = &probe.greeting["protocol"];
        if spoken.as_int() != Some(PROTOCOL) {
            return unusable(format!(
                "the probe speaks version {}, not {PROTOCOL}; build it again",
                spoken.line()
            ));
        }
        Ok(probe)
    }

    fn next(&mut self) -> Result<Value> {
        let until = Instant::now() + Duration::from_secs_f64(self.timeout);
        let line = loop {
            if self.stop.load(Ordering::Relaxed) {
                return unusable("stopped");
            }
            let left = until.saturating_duration_since(Instant::now());
            match self.lines.next(left.min(Duration::from_millis(200))) {
                Ok(line) => break line,
                Err(Silence::Ended) => return unusable("the probe ended"),
                Err(Silence::Late) if left.is_zero() => {
                    return unusable(format!("no answer within {} seconds", self.timeout));
                }
                Err(Silence::Late) => {}
            }
        };
        let Ok(value) = Value::parse(&line) else {
            return unusable("the probe answered something else than JSON");
        };
        if value.as_map().is_none() {
            return unusable("the probe answered something else than an object");
        }
        Ok(value)
    }

    fn answer(&mut self, id: &str, request: &Value) -> Result<Value> {
        if !self.lines.send(request) {
            return unusable("the probe ended");
        }
        let answer = self.next()?;
        if answer["id"].as_str() != Some(id) {
            return unusable("the probe answered another input");
        }
        check(&answer).map_err(|error| match error {
            Error::Refused(why) => Error::Unusable(format!("the probe answered with {why}")),
            other => other,
        })?;
        Ok(answer)
    }
}

impl Answers for Probe {
    /// What was seen for one input; the answer has an `error` if it could not be used.
    fn ask(&mut self, id: &str, typed: Typed, modes: &[&str], limit: i64) -> Result<Value> {
        for mode in modes {
            choice(mode, "mode", &MODES)?;
        }
        let (name, text) = match typed {
            Typed::Reading(text) => ("reading", text),
            Typed::Keys(text) => ("keys", text),
        };
        let mut request = crate::object! {
            "id": checked(id, "id")?,
            "modes": modes.iter().copied().collect::<Value>(),
            "limit": number(limit, "limit", 1, 100)?,
        };
        request.set(name, checked(text, name)?);
        let answer = self.answer(id, &request);
        if answer.is_err() {
            self.lines.close();
        }
        answer
    }
}

fn check(answer: &Value) -> Result<()> {
    let left_out = || Error::Unusable("the probe left something out".into());
    let mut seen = HashSet::new();
    let observations = answer["observations"].as_list().ok_or_else(left_out)?;
    for item in observations {
        let limit = item["limit"].as_int().ok_or_else(left_out)?;
        let limit = number(limit, "limit", 1, 100)?;
        let stage = choice(
            item["stage"].as_str().ok_or_else(left_out)?,
            "stage",
            &STAGES,
        )?;
        let mode = choice(item["mode"].as_str().ok_or_else(left_out)?, "mode", &MODES)?;
        if !seen.insert((stage, mode, limit)) {
            return unusable(format!(
                "the probe answered twice for {stage}, {mode}, {limit}"
            ));
        }
        for candidate in item["candidates"].as_list().ok_or_else(left_out)? {
            for name in ["reading", "surface", "origin"] {
                candidate::text(candidate.get(name).ok_or_else(left_out)?, name)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEEN: &str = r#"{"stage":"ranked","mode":"diagnostic","limit":100,"reading":"あ","candidates":[{"reading":"あ","surface":"亜","origin":"search"}]}"#;

    /// A shell that greets, and runs `body` for every line.
    fn made(protocol: i64, body: &str, timeout: f64) -> Result<Probe> {
        let script = format!(
            "echo '{{\"protocol\":{protocol},\"firstPage\":8}}'; seen='{SEEN}'; while read -r line; do {body}\ndone"
        );
        let words = ["/bin/sh", "-c", &script].map(OsString::from);
        Probe::with(&words, Path::new("none"), timeout, Arc::default())
    }

    fn ask(probe: &mut Probe, id: &str) -> Result<Value> {
        probe.ask(id, Typed::Reading("そしき"), &["conversion"], 100)
    }

    #[test]
    fn one_process_answers_in_order() {
        let body =
            r#"printf '{"id":"%s","observations":[%s],"asked":%s}\n' "$((n+=1))" "$seen" "$line";"#;
        let mut probe = made(1, body, 10.0).unwrap();
        let first = ask(&mut probe, "1").unwrap();
        let wanted = r#"{"id": "1", "modes": ["conversion"], "limit": 100, "reading": "そしき"}"#;
        assert_eq!(first["asked"].line(), wanted);
        let typed = Typed::Keys("soshiki");
        let second = probe.ask("2", typed, &["conversion"], 9).unwrap();
        assert_eq!(second["asked"]["keys"].as_str(), Some("soshiki"));
        assert!(second["asked"].get("reading").is_none());
        probe.lines.close();
        assert!(probe.lines.process.wait().unwrap().success());
    }

    #[test]
    fn faults_are_noticed_and_end_the_probe() {
        let one = |id: &str, seen: &str| {
            format!("printf '%s\\n' '{{\"id\":\"{id}\",\"observations\":[{seen}]}}';")
        };
        for body in [
            one("other", ""),
            "echo text;".into(),
            "exit 3;".into(),
            "echo '[1]';".into(),
            r#"echo '{"id":"1"}';"#.into(),
            one("1", &format!("{SEEN},{SEEN}")),
            one("1", &SEEN.replace("ranked", "new")),
            one("1", &SEEN.replace("亜", "a\\n")),
            one("1", &SEEN.replace("\"surface\":\"亜\",", "")),
            one("1", &SEEN.replace(":100", ":101")),
            "printf '{'; exit 0;".into(),
        ] {
            let mut probe = made(1, &body, 10.0).unwrap();
            let failed = ask(&mut probe, "1");
            assert!(
                matches!(failed, Err(Error::Unusable(_))),
                "{body}: {failed:?}"
            );
            assert!(probe.lines.process.try_wait().unwrap().is_some());
            assert!(ask(&mut probe, "1").is_err());
        }
    }

    #[test]
    fn a_probe_that_hangs_is_ended() {
        let mut probe = made(1, "sleep 60;", 1.0).unwrap();
        let started = Instant::now();
        let failed = ask(&mut probe, "1").unwrap_err().to_string();
        assert_eq!(failed, "no answer within 1 seconds");
        assert!(probe.lines.process.try_wait().unwrap().is_some());
        assert!(started.elapsed() < Duration::from_secs(9));
    }

    #[test]
    fn another_version_is_refused() {
        let failed = made(2, ":;", 10.0).err().unwrap().to_string();
        assert!(failed.contains("build it again"));
        let words = [OsString::from("/nonexistent/probe")];
        assert!(Probe::with(&words, Path::new("none"), 1.0, Arc::default()).is_err());
    }

    /// The probe itself, with an engine made up of answers that are recorded.
    #[test]
    fn the_real_program_with_recorded_answers() {
        let root = crate::paths::root().unwrap();
        if !root.join(BINARY).is_file() {
            return;
        }
        let recorded = root.join("Tests/Fixtures/quality-gate/engine.jsonl");
        let setting = Setting {
            timeout: 30.0,
            recorded: Some(&recorded),
            ..Setting::default()
        };
        let mut probe = Probe::start(&root, setting).unwrap();
        let long = "あ".repeat(257);
        let answer = probe
            .ask("1", Typed::Reading(&long), &["conversion"], 60)
            .unwrap();
        assert!(answer["error"].as_str().is_some());
        let answer = probe
            .ask("2", Typed::Keys("kyou"), &["conversion"], 60)
            .unwrap();
        assert_eq!(answer["reading"].as_str(), Some("きょう"));
    }

    /// Where the keys of a generated input say something else than the app reads, the
    /// input would measure nothing.
    #[test]
    fn the_app_reads_the_keys_as_expected() {
        let root = crate::paths::root().unwrap();
        if !root.join(BINARY).is_file() {
            return;
        }
        let recorded = root.join("Tests/Fixtures/quality-gate/engine.jsonl");
        let setting = Setting {
            timeout: 30.0,
            recorded: Some(&recorded),
            ..Setting::default()
        };
        let mut probe = Probe::start(&root, setting).unwrap();
        for record in crate::generate::generate(&root, 1000, 42, true)
            .unwrap()
            .records
        {
            let [id, reading, unfinished] =
                ["id", "reading", "unfinished"].map(|n| record[n].as_str().unwrap());
            if let Some(keys) = record["typed_keys"].as_str() {
                let answer = probe.ask(id, Typed::Keys(keys), &[], 1).unwrap();
                assert_eq!(answer["reading"].as_str(), Some(reading), "{keys}");
                assert_eq!(answer["unfinished"].as_str(), Some(unfinished), "{keys}");
            }
        }
    }
}
