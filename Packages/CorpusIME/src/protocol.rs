//! Requests and answers in JSON, the same for the command line and for `ffi`.
use crate::{emoji, everyday, explain, finish, names, normalize, symbols, v2, Engine, CANCELLED};
use serde::Deserialize;
use std::{
    io,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc,
    },
    time::Instant,
};

#[derive(Deserialize)]
pub struct Request {
    reading: String,
    limit: usize,
    #[serde(default)]
    pub id: u64,
    /// Asks for candidates in their last order, with phrases. Without it they
    /// are still to be ranked.
    #[serde(default, rename = "final")]
    is_final: bool,
    /// Asks for the readings of written text instead.
    #[serde(default)]
    written: bool,
    /// Asks how natural these are next to the reading instead.
    #[serde(default)]
    among: Vec<String>,
    /// With a trace only: how this spelling is made, and where it is lost.
    #[serde(default)]
    explain: Option<String>,
    /// With `explain`: the most milliseconds it may take.
    #[serde(default)]
    budget: Option<u64>,
    /// With a trace only: the words of each candidate's path, for learning.
    #[serde(default)]
    paths: bool,
    /// The engine that answers, v1 unless asked; see `v2`.
    #[serde(default)]
    pub engine: Option<v2::EngineChoice>,
    /// The adapter contract the caller expects, if it names one.
    #[serde(default)]
    adapter: Option<u32>,
    /// What only v2 uses. v1 ignores it, except that nothing is kept of
    /// protected and private input.
    #[serde(flatten)]
    conversion: v2::Fields,
}
/// Giving up a request arrives while it is being answered.
#[derive(Deserialize)]
#[serde(untagged)]
enum Message {
    /// With `forget`, also nothing is to be left of the requests before.
    Cancel {
        cancel: u64,
        #[serde(default)]
        forget: bool,
    },
    Request(Request),
}
pub enum Asked {
    Answer(Request),
    /// In its turn, once everything before is answered. It has no answer.
    Forget,
}
/// Requests in order. Those given up are noted at once, on the reading thread.
pub fn requests(
    input: impl io::BufRead + Send + 'static,
    given_up: Arc<AtomicU64>,
) -> mpsc::Receiver<Result<Asked, String>> {
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        for line in input.lines() {
            let message = line
                .map_err(|e| e.to_string())
                .and_then(|l| serde_json::from_str(&l).map_err(|e| e.to_string()));
            let request = match message {
                Ok(Message::Cancel { cancel, forget }) => {
                    given_up.fetch_max(cancel, Ordering::Relaxed);
                    if !forget {
                        continue;
                    }
                    Ok(Asked::Forget)
                }
                Ok(Message::Request(request)) => Ok(Asked::Answer(request)),
                Err(error) => Err(error),
            };
            if sender.send(request).is_err() {
                break;
            }
        }
    });
    receiver
}
fn answer(
    engine: &mut Engine,
    request: Request,
    trace: bool,
    route: &mut v2::Route,
) -> Result<serde_json::Value, String> {
    if engine.cancelled() {
        return Err(CANCELLED.into());
    }
    if request.written {
        let readings = engine.readings(&request.reading, request.limit)?;
        return Ok(serde_json::json!({ "surfaces": readings }));
    }
    if !request.among.is_empty() {
        let mut readings = request.among;
        readings.insert(0, request.reading);
        let (surfaces, costs): (Vec<_>, Vec<_>) = engine.compare(&readings)?.into_iter().unzip();
        return Ok(serde_json::json!({ "surfaces": surfaces, "costs": costs }));
    }
    if request.is_final {
        if !(1..=100).contains(&request.limit) {
            return Err("Invalid candidate limit".into());
        }
        let (surfaces, alternatives) =
            v2::search(engine, &request.reading, &request.conversion, 100, route)?;
        let mut surfaces = finish::ordered(surfaces, &normalize(&request.reading));
        surfaces.truncate(request.limit);
        let phrases = finish::phrases(&surfaces, &alternatives);
        return Ok(serde_json::json!({ "surfaces": surfaces, "phrases": phrases }));
    }
    let start = Instant::now();
    engine.paths = trace && request.paths;
    let found = v2::search(
        engine,
        &request.reading,
        &request.conversion,
        request.limit,
        route,
    );
    engine.paths = false;
    let (surfaces, alternatives) = found?;
    let elapsed = start.elapsed().as_secs_f64() * 1000.0;
    if !trace {
        return Ok(serde_json::json!({ "surfaces": surfaces }));
    }
    let reading = normalize(&request.reading);
    let explanation = match &request.explain {
        Some(surface) => explain::explain(
            engine,
            &request.reading,
            surface,
            request.budget.map(std::time::Duration::from_millis),
        )?,
        None => serde_json::Value::Null,
    };
    let typed = alternatives.iter().any(|a| a.typed.is_some());
    let mut payload = serde_json::json!({
        "explanation": explanation,
        "surfaces": surfaces,
        "alternatives": alternatives,
        "searchMilliseconds": elapsed,
        "nameSpellings": names::spellings(&reading),
        "everydaySpelling": everyday::spelling(&reading),
        "emojiCandidates": emoji::placed(&reading),
        "symbolCandidates": symbols::candidates(&reading),
        "symbolWordPriority": symbols::word_priority(&reading)
    });
    if typed {
        payload["typedFeatures"] = v2::ranking::TYPED_FEATURES.as_slice().into();
    }
    Ok(payload)
}
/// The whole answer to a request. One that was given up is an answer too.
pub fn respond(
    engine: &mut Engine,
    request: Request,
    trace: bool,
) -> Result<serde_json::Value, String> {
    let id = request.id;
    engine.request = id;
    let mut route = v2::Route::new(request.engine.unwrap_or_default(), request.adapter)?;
    let hidden = request.conversion.privacy() != v2::request::Privacy::Ordinary;
    let found = engine.apart(hidden, |engine| answer(engine, request, trace, &mut route));
    let mut payload = match found {
        Err(e) if e == CANCELLED => serde_json::json!({ "surfaces": [], "cancelled": true }),
        other => other?,
    };
    route.annotate(&mut payload);
    if id != 0 {
        payload["id"] = id.into();
    }
    Ok(payload)
}
