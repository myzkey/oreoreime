//! `oreoreime-corpus worker --configuration PROFILE [--bundled]`: the worker over
//! lines of JSON, as `worker.py` was spoken to. With `--bundled`, the files of the
//! profile are in its folder (`bundled`).
//!
//! Requests are answered in order. One that is given up (`{"cancel": N}`) is
//! noted at once, while an earlier one is still being answered. With
//! `"forget": true` beside it, nothing is kept of what was asked before; that has
//! no answer, and a worker that does not know it only sees `cancel`. What is not a
//! request ends the program with an error, like the end of a file that it cannot
//! do without; the input method then starts a new one. The end of the input ends
//! it once everything before is answered.
use super::{give_up, Request, Worker};
use crate::options::argument;
use serde_json::Value;
use std::{
    fs,
    io::{self, BufRead, Read, Write},
    path::Path,
    sync::{atomic::AtomicU64, mpsc, Arc},
    thread,
};

const LONGEST_PROFILE: u64 = 1 << 20;
/// The longest request that can be right is far shorter.
const LONGEST_LINE: usize = 1 << 20;

/// The next line without its end. None at the end of the input, where a line that
/// was not finished is dropped.
fn line(input: &mut impl BufRead) -> Option<Result<Vec<u8>, &'static str>> {
    let mut line = Vec::new();
    let most = LONGEST_LINE as u64 + 1;
    match input.by_ref().take(most).read_until(b'\n', &mut line) {
        Err(_) => None,
        Ok(_) if line.last() == Some(&b'\n') => {
            line.pop();
            Some(Ok(line))
        }
        Ok(_) if line.len() > LONGEST_LINE => Some(Err("Invalid request")),
        Ok(_) => None,
    }
}

enum Asked {
    Answer(Request),
    /// In its turn, once everything before is answered.
    Forget,
}

/// Requests in order; an error is the last.
fn requests(
    mut input: impl BufRead + Send + 'static,
    given_up: Arc<AtomicU64>,
) -> mpsc::Receiver<Result<Asked, &'static str>> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        while let Some(line) = line(&mut input) {
            let message = line.and_then(|line| {
                serde_json::from_slice::<Value>(&line).map_err(|_| "Invalid request")
            });
            if let Ok(message) = &message {
                let cancel = &message["cancel"];
                if cancel.is_i64() || cancel.is_u64() {
                    give_up(&given_up, cancel.as_u64().unwrap_or(0));
                    if message["forget"] == true && sender.send(Ok(Asked::Forget)).is_err() {
                        break;
                    }
                    continue;
                }
            }
            let request = message.and_then(|message| Request::parse(&message));
            let request = request.map(Asked::Answer);
            let last = request.is_err();
            if sender.send(request).is_err() || last {
                break;
            }
        }
    });
    receiver
}

/// Answers all of INPUT.
pub(super) fn serve(
    worker: &mut Worker,
    input: impl BufRead + Send + 'static,
    output: &mut impl Write,
) -> Result<(), String> {
    let mut reported = false;
    for request in requests(input, worker.given_up()) {
        let request = match request? {
            Asked::Answer(request) => request,
            Asked::Forget => {
                worker.forget();
                continue;
            }
        };
        let answer = worker.answer(&request)?;
        writeln!(output, "OREOREIME:{answer}")
            .and_then(|()| output.flush())
            .map_err(|_| "The input method is gone")?;
        if let Some(why) = worker.unusable().filter(|_| !reported) {
            eprintln!("Answering from the dictionary alone: {why}");
            reported = true;
        }
    }
    Ok(())
}

pub fn run(args: &[String]) -> Result<(), String> {
    // What a panic says may quote what was being converted.
    std::panic::set_hook(Box::new(|panic| {
        let place = panic
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()));
        eprintln!("Internal error at {}", place.unwrap_or_default());
    }));
    let path = argument(args, "--configuration").ok_or("--configuration required")?;
    let mut profile = Vec::new();
    fs::File::open(&path)
        .and_then(|file| file.take(LONGEST_PROFILE).read_to_end(&mut profile))
        .map_err(|e| format!("The configuration cannot be read: {}", e.kind()))?;
    let mut profile: Value =
        serde_json::from_slice(&profile).map_err(|_| "The configuration is not JSON")?;
    if args.iter().any(|a| a == "--bundled") {
        // Its own folder once every link is resolved, as the app started it.
        let real = Path::new(&path).canonicalize();
        let real = real.map_err(|_| "The configuration cannot be resolved")?;
        let folder = real.parent().ok_or("The configuration has no folder")?;
        super::bundled::resolve(&mut profile, folder)?;
    }
    let mut worker = Worker::open(&profile)?;
    serve(
        &mut worker,
        io::BufReader::new(io::stdin()),
        &mut io::stdout().lock(),
    )
}
