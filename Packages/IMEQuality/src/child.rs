//! A program that answers line by line, and may stop answering.
use crate::value::Value;
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{channel, Receiver, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

const MAX_LINE: u64 = 16 << 20;
/// What the search and the worker put before an answer.
const PREFIX: &[u8] = b"OREOREIME:";

/// Why there is no line.
#[derive(Debug, PartialEq)]
pub enum Silence {
    Late,
    Ended,
}

pub struct Lines {
    pub process: Child,
    input: Option<ChildStdin>,
    lines: Receiver<Vec<u8>>,
}

impl Lines {
    pub fn start(command: &mut Command) -> io::Result<Self> {
        let mut process = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let (send, lines) = channel();
        if let Some(output) = process.stdout.take() {
            thread::spawn(move || {
                let mut output = BufReader::new(output);
                loop {
                    let mut line = Vec::new();
                    let read = output.by_ref().take(MAX_LINE).read_until(b'\n', &mut line);
                    let whole = read.is_ok() && line.ends_with(b"\n");
                    // The end of the lines is noticed by whoever waits for one.
                    if !whole || send.send(line).is_err() {
                        break;
                    }
                }
            });
        }
        Ok(Self {
            input: process.stdin.take(),
            process,
            lines,
        })
    }

    /// False when nobody reads any more.
    pub fn send(&mut self, request: &Value) -> bool {
        let line = request.line() + "\n";
        self.input
            .as_mut()
            .is_some_and(|input| input.write_all(line.as_bytes()).is_ok() && input.flush().is_ok())
    }

    pub fn next(&mut self, patience: Duration) -> Result<Vec<u8>, Silence> {
        self.lines.recv_timeout(patience).map_err(|e| match e {
            RecvTimeoutError::Timeout => Silence::Late,
            RecvTimeoutError::Disconnected => Silence::Ended,
        })
    }

    /// The next answer of the search or the worker; other lines are passed over.
    pub fn answer(&mut self, seconds: f64) -> Result<Vec<u8>, Silence> {
        let until = Instant::now() + Duration::from_secs_f64(seconds);
        loop {
            let line = self.next(until.saturating_duration_since(Instant::now()))?;
            if let Some(answer) = line.strip_prefix(PREFIX) {
                return Ok(answer.trim_ascii_end().to_vec());
            }
        }
    }

    /// Ends with its input; made to end when it does not.
    pub fn close(&mut self) {
        extern "C" {
            fn kill(process: i32, signal: i32) -> i32;
        }
        self.input = None;
        for attempt in 0..3 {
            match attempt {
                0 => {}
                // SAFETY: a signal to a child that has not been waited for yet, so the
                // number cannot belong to another process.
                1 => _ = unsafe { kill(self.process.id() as i32, 15) },
                _ => _ = self.process.kill(),
            }
            let until = Instant::now() + Duration::from_secs(2);
            while Instant::now() < until {
                if !matches!(self.process.try_wait(), Ok(None)) {
                    return;
                }
                thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

impl Drop for Lines {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(script: &str) -> Lines {
        Lines::start(Command::new("/bin/sh").args(["-c", script])).unwrap()
    }

    #[test]
    fn only_answers_are_taken_for_answers() {
        let mut one = shell("echo hello; read x; echo \"OREOREIME:$x\"");
        assert!(one.send(&Value::from("a")));
        assert_eq!(one.answer(5.0).unwrap(), b"\"a\"");
        assert_eq!(one.answer(5.0), Err(Silence::Ended));
        assert_eq!(shell("sleep 9").answer(0.05), Err(Silence::Late));
    }
}
