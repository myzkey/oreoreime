//! Two fixed pages for the probes that type into a browser by hand
//! (Tools/InputCasesProbe.swift, Tools/RealAppProbe.swift and
//! Tools/CandidatePositionProbe.swift). They know the address, so the port is
//! theirs. Only this computer can connect, and no file is chosen by a request.
use crate::failure::{Failure, Result};
use crate::options::Options;
use crate::{files, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

const PORT: u16 = 18761;
/// More than any browser sends.
const LONGEST_REQUEST: u64 = 64 * 1024;
const PROBE: &str = r#"<!doctype html><html lang="ja"><meta charset="utf-8">
<title>OreoreIME 検証専用</title>
<style>body{font:18px system-ui;max-width:720px;margin:60px auto;padding:24px}
textarea{box-sizing:border-box;width:100%;height:220px;font:28px system-ui;padding:16px}
button{font:inherit;margin-top:16px}</style>
<h1>OreoreIME 検証専用</h1><p>soshiki → Space → Enter</p>
<form><textarea aria-label="IME検証欄" autocomplete="off" spellcheck="false"></textarea>
<button type="reset">検証欄をクリア</button></form></html>"#;

struct Pages {
    position: String,
}

impl Pages {
    fn read(root: &Path) -> Result<Self> {
        let cases = json::read(&root.join("Tools/candidate-position-cases.json"))?;
        let page = files::read(&root.join("Tools/candidate-position.html"))?;
        let place = "/*POSITION_CASES*/ {}";
        if !page.contains(place) {
            return Err("Tools/candidate-position.html has no place for the cases".into());
        }
        let position = page.replace(place, json::one_line(&cases).trim_end());
        Ok(Self { position })
    }

    fn answer(&self, request: &str) -> String {
        let mut words = request.split(' ');
        let (body, scripts) = match (words.next(), words.next()) {
            (Some("GET"), Some("/ime-probe")) => (PROBE, ""),
            (Some("GET"), Some("/candidate-position")) => (
                self.position.as_str(),
                "script-src 'unsafe-inline'; frame-src 'self' about:; ",
            ),
            (Some("GET"), _) => return refusal("404 Not Found"),
            _ => return refusal("501 Not Implemented"),
        };
        format!(
            "HTTP/1.0 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nContent-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; {scripts}form-action 'none'; frame-ancestors 'none'\r\n\r\n{body}",
            body.len()
        )
    }
}

fn refusal(status: &str) -> String {
    format!("HTTP/1.0 {status}\r\nContent-Length: 0\r\n\r\n")
}

fn serve(mut stream: TcpStream, pages: &Pages) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut lines = BufReader::new((&stream).take(LONGEST_REQUEST)).lines();
    let Some(request) = lines.next().transpose()? else {
        return Ok(());
    };
    // The rest says nothing that matters, but it has to be read.
    for line in lines {
        if line?.is_empty() {
            break;
        }
    }
    stream.write_all(pages.answer(&request).as_bytes())
}

fn listen(listener: TcpListener, pages: Pages) {
    let pages = Arc::new(pages);
    for stream in listener.incoming().flatten() {
        // Browsers open connections that they do not use at once.
        let pages = Arc::clone(&pages);
        std::thread::spawn(move || serve(stream, &pages));
    }
}

pub fn run(root: &Path, arguments: &[String]) -> Result<()> {
    let options = Options::parse(arguments, &["--port"], &[], 0)?;
    let port = match options.value("--port") {
        None => PORT,
        Some(port) => port
            .parse()
            .map_err(|_| Failure::usage("--port needs a port"))?,
    };
    let pages = Pages::read(root)?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
    println!("http://{}/ime-probe", listener.local_addr()?);
    listen(listener, pages);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{arguments, repository};

    fn asked(address: std::net::SocketAddr, request: &str) -> String {
        let mut stream = TcpStream::connect(address).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        answer
    }

    #[test]
    fn only_the_two_pages_are_served() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let pages = Pages::read(&repository()).unwrap();
        std::thread::spawn(move || listen(listener, pages));
        // One that says nothing does not hold up the others.
        let _silent = TcpStream::connect(address).unwrap();
        let get = |path: &str| {
            let request = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n");
            asked(address, &request)
        };
        let probe = get("/ime-probe");
        let (head, body) = probe.split_once("\r\n\r\n").unwrap();
        assert!(head.starts_with("HTTP/1.0 200 OK\r\n"));
        assert!(head.contains(&format!("Content-Length: {}\r\n", body.len())));
        assert!(head.contains("default-src 'none'") && !head.contains("script-src"));
        assert_eq!(body, PROBE);
        let position = get("/candidate-position");
        assert!(position.contains("script-src 'unsafe-inline'"));
        assert!(position.contains("const cases = {\"") && !position.contains("POSITION_CASES"));
        for path in ["/", "/ime-probe/", "/../Package.swift", "/ime-probe?x"] {
            assert!(get(path).starts_with("HTTP/1.0 404 "), "{path}");
        }
        assert!(asked(address, "POST /ime-probe HTTP/1.1\r\n\r\n").starts_with("HTTP/1.0 501 "));
    }

    #[test]
    fn the_port_is_a_number() {
        for wrong in [&["--port", "x"][..], &["--port", "70000"], &["file"]] {
            assert!(run(&repository(), &arguments(wrong)).is_err());
        }
    }
}
