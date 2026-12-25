//! Signing in with Google in the system's browser. The browser hands a
//! one-time code to a port that only this computer can reach, and only the
//! app that made the matching verifier can trade it for a session.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as BASE64;
use sha2::{Digest, Sha256};

/// As long as the server remembers a sign-in that was started.
const PATIENCE: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Code(String),
    /// Closed or refused, in the browser or in the app.
    Cancelled,
    Failed,
}

/// A sign-in the browser hasn't finished yet.
pub struct Attempt {
    listener: TcpListener,
    state: String,
    pub verifier: String,
    /// Set to give up.
    pub cancel: Arc<AtomicBool>,
}

fn random() -> io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::getrandom(&mut bytes).map_err(|e| io::Error::other(e.to_string()))?;
    Ok(BASE64.encode(bytes))
}

impl Attempt {
    pub fn new() -> io::Result<Attempt> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        Ok(Attempt { listener, state: random()?, verifier: random()?, cancel: Arc::default() })
    }

    /// The page to open in the browser.
    pub fn url(&self, server: &str) -> io::Result<String> {
        let port = self.listener.local_addr()?.port();
        let challenge = BASE64.encode(Sha256::digest(&self.verifier));
        let state = &self.state;
        Ok(format!("{server}/api/auth/google/start?native_port={port}&state={state}&code_challenge={challenge}"))
    }

    /// Waits for the browser to come back.
    pub fn wait(&self) -> Outcome {
        let start = Instant::now();
        while start.elapsed() < PATIENCE && !self.cancel.load(Ordering::Relaxed) {
            match self.listener.accept() {
                Ok((stream, _)) => {
                    if let Some(outcome) = self.answer(stream) {
                        return outcome;
                    }
                }
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        }
        Outcome::Cancelled
    }

    /// Answers one request. Browsers also ask for icons, or connect without
    /// asking anything; those are not the answer yet.
    fn answer(&self, mut stream: TcpStream) -> Option<Outcome> {
        stream.set_nonblocking(false).ok()?;
        stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
        let mut line = String::new();
        BufReader::new((&stream).take(8 << 10)).read_line(&mut line).ok()?;
        let outcome = self.read(&line);
        let (status, message) = match &outcome {
            Some(Outcome::Code(_)) => ("200 OK", "You are signed in. You can close this page and go back to Ligma."),
            Some(Outcome::Cancelled) => ("200 OK", "Sign-in was cancelled. You can close this page."),
            Some(Outcome::Failed) => ("200 OK", "Sign-in didn't work. Close this page and try again in Ligma."),
            None => ("404 Not Found", "Nothing here."),
        };
        let page = format!(
            "<!doctype html><meta charset=utf-8><title>Ligma</title>\
             <body style=\"font:15px system-ui;color:#27272a;display:grid;place-items:center;height:90vh\"><p>{message}"
        );
        let head = format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {}\r\nCache-Control: no-store\r\n\
             Referrer-Policy: no-referrer\r\nConnection: close\r\n\r\n",
            page.len()
        );
        let _ = stream.write_all((head + &page).as_bytes());
        // Closing with unread input could cut off the answer.
        let _ = stream.shutdown(std::net::Shutdown::Write);
        let _ = io::copy(&mut (&stream).take(64 << 10), &mut io::sink());
        outcome
    }

    fn read(&self, line: &str) -> Option<Outcome> {
        let query = line.strip_prefix("GET /callback?")?.split(' ').next()?;
        // Everything the server sends here is URL-safe as it is.
        let get = |name| query.split('&').filter_map(|p| p.split_once('=')).find(|(k, _)| *k == name).map(|(_, v)| v);
        if get("state") != Some(self.state.as_str()) {
            return None;
        }
        Some(match (get("code"), get("error")) {
            (Some(code), _) => Outcome::Code(code.to_string()),
            (None, Some("cancelled")) => Outcome::Cancelled,
            _ => Outcome::Failed,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(a: &Attempt, path: &str) -> String {
        let mut s = TcpStream::connect(a.listener.local_addr().unwrap()).unwrap();
        write!(s, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
        s.shutdown(std::net::Shutdown::Write).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    #[test]
    fn only_the_browser_that_was_sent_out_can_sign_in() {
        let a = Attempt::new().unwrap();
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| a.wait());
            assert!(ask(&a, "/favicon.ico").starts_with("HTTP/1.1 404"));
            assert!(ask(&a, "/callback?code=evil&state=other").starts_with("HTTP/1.1 404"));
            let ok = ask(&a, &format!("/callback?code=abc-1_2&state={}", a.state));
            assert!(ok.contains("You are signed in"));
            assert_eq!(waiting.join().unwrap(), Outcome::Code("abc-1_2".into()));
        });
    }

    #[test]
    fn giving_up_ends_the_wait() {
        let a = Attempt::new().unwrap();
        a.cancel.store(true, Ordering::Relaxed);
        assert_eq!(a.wait(), Outcome::Cancelled);
        assert_eq!(a.read(&format!("GET /callback?error=cancelled&state={} HTTP/1.1", a.state)), Some(Outcome::Cancelled));
        assert_eq!(a.read(&format!("GET /callback?error=failed&state={} HTTP/1.1", a.state)), Some(Outcome::Failed));
    }
}
