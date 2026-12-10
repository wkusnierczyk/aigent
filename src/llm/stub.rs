//! A local HTTP server with canned replies, for the provider tests. It listens on 127.0.0.1 only.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use super::http::Limits;

/// How long a silent stub holds its connection: far beyond the limits the tests use.
const HOLD: Duration = Duration::from_secs(5);

/// Limits short enough for a test.
pub(crate) const QUICK: Limits = Limits {
    call: Duration::from_millis(400),
    connect: Duration::from_millis(400),
    retry_wait: Duration::from_millis(10),
    retry_cap: Duration::from_millis(1500),
};

/// What the stub does with one connection.
pub(crate) enum Reply {
    /// Answer with this status, these extra headers and this body.
    Http(u16, Vec<(String, String)>, String),
    /// Read the request and never answer.
    Hang,
    /// Send the headers and half a body, then nothing.
    StallInBody,
}

impl Reply {
    /// A JSON answer with this status.
    pub(crate) fn json(status: u16, body: &str) -> Self {
        Self::Http(status, Vec::new(), body.to_string())
    }

    /// The same answer with one more header.
    pub(crate) fn header(self, name: &str, value: &str) -> Self {
        match self {
            Self::Http(status, mut headers, body) => {
                headers.push((name.to_string(), value.to_string()));
                Self::Http(status, headers, body)
            }
            other => other,
        }
    }
}

/// A running stub.
pub(crate) struct Stub {
    /// Its base URL, `http://127.0.0.1:<port>`.
    pub(crate) url: String,
    requests: Arc<Mutex<Vec<String>>>,
}

impl Stub {
    /// The number of requests received so far.
    pub(crate) fn hits(&self) -> usize {
        self.requests
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    /// The raw text of request `n`, header names in lower case.
    pub(crate) fn request(&self, n: usize) -> String {
        self.requests.lock().unwrap_or_else(PoisonError::into_inner)[n].clone()
    }
}

/// Serve `replies`, one for each connection in turn, then stop listening.
pub(crate) fn serve(replies: Vec<Reply>) -> Stub {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let requests = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&requests);
    thread::spawn(move || {
        for reply in replies {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let request = read_request(&mut stream);
            seen.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(request);
            match reply {
                Reply::Http(status, headers, body) => {
                    let extra: String = headers
                        .iter()
                        .map(|(name, value)| format!("{name}: {value}\r\n"))
                        .collect();
                    let _ = write!(
                        stream,
                        "HTTP/1.1 {status} Stub\r\nContent-Type: application/json\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                }
                Reply::Hang => {
                    thread::spawn(move || {
                        thread::sleep(HOLD);
                        drop(stream);
                    });
                }
                Reply::StallInBody => {
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 100\r\n\r\n{{\"a\":"
                    );
                    let _ = stream.flush();
                    thread::spawn(move || {
                        thread::sleep(HOLD);
                        drop(stream);
                    });
                }
            }
        }
    });
    Stub { url, requests }
}

/// Read one request: the headers, then `Content-Length` bytes. Header names come back in lower
/// case, the body as sent.
fn read_request(stream: &mut TcpStream) -> String {
    let mut data = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = stream.read(&mut buf).unwrap_or(0);
        data.extend_from_slice(&buf[..n]);
        let text = String::from_utf8_lossy(&data).to_string();
        if let Some(pos) = text.find("\r\n\r\n") {
            let head = text[..pos].to_lowercase();
            let len = head
                .lines()
                .find_map(|l| l.strip_prefix("content-length:"))
                .and_then(|v| v.trim().parse::<usize>().ok())
                .unwrap_or(0);
            if data.len() >= pos + 4 + len || n == 0 {
                return format!("{head}{}", &text[pos..]);
            }
        }
        if n == 0 {
            return text;
        }
    }
}
