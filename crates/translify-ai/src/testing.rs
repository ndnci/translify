//! Fakes for tests, so that none reaches the network: [`FakeChat`] answers with a function and
//! records every request; [`FakeServer`] is a provider on this machine, for what happens on the
//! wire, such as answers that never come; [`FakeClock`] makes hours pass at once.

use std::cell::RefCell;
use std::fmt;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};

use crate::Error;
use crate::chat::{Chat, ChatRequest, ChatResponse};
use crate::wait::Clock;

/// The answering function of a [`FakeChat`].
type Responder<'a> = Box<dyn Fn(&ChatRequest) -> Result<String, Error> + 'a>;

/// A [`Chat`] that answers with a function instead of a model.
pub struct FakeChat<'a> {
    respond: Responder<'a>,
    requests: RefCell<Vec<ChatRequest>>,
}

impl<'a> FakeChat<'a> {
    /// A fake whose answer to each request is the text `respond` returns.
    pub fn new(respond: impl Fn(&ChatRequest) -> Result<String, Error> + 'a) -> Self {
        Self { respond: Box::new(respond), requests: RefCell::new(Vec::new()) }
    }

    /// Every request received so far.
    pub fn requests(&self) -> Vec<ChatRequest> {
        self.requests.borrow().clone()
    }
}

impl Chat for FakeChat<'_> {
    fn complete(&self, request: &ChatRequest) -> Result<ChatResponse, Error> {
        self.requests.borrow_mut().push(request.clone());
        (self.respond)(request).map(|content| ChatResponse { content, usage: None })
    }
}

impl fmt::Debug for FakeChat<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("FakeChat").field("requests", &self.requests.borrow().len()).finish_non_exhaustive()
    }
}

/// A clock whose sleeps end at once and move it forward.
#[derive(Debug)]
pub struct FakeClock {
    start: SystemTime,
    slept: Mutex<Duration>,
}

impl Default for FakeClock {
    fn default() -> Self {
        Self { start: SystemTime::now(), slept: Mutex::default() }
    }
}

impl Clock for FakeClock {
    fn now(&self) -> SystemTime {
        self.start + self.elapsed()
    }

    fn elapsed(&self) -> Duration {
        *self.slept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn sleep(&self, duration: Duration) {
        *self.slept.lock().unwrap_or_else(PoisonError::into_inner) += duration;
    }
}

/// What a [`FakeServer`] does with a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    /// A chat completion with this content.
    Completion(String),
    /// This status and body.
    Http(u16, String),
    /// This status, with this header and body.
    HttpWith(u16, (&'static str, String), String),
    /// Nothing: the connection stays open.
    Silence,
    /// The headers of a successful answer, then nothing.
    HeadersOnly,
    /// The headers, then spaces without end, as a provider keeping the connection open.
    Spaces,
}

/// A request received by a [`FakeServer`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Received {
    /// The path: `/chat/completions`.
    pub path: String,
    /// The `Authorization` header.
    pub authorization: Option<String>,
    /// The JSON body, `null` without one.
    pub body: Value,
}

/// A provider on this machine: it answers each request with a function of its number, from 1,
/// and its JSON body (`null` without one).
pub struct FakeServer {
    address: SocketAddr,
    received: Arc<Mutex<Vec<Received>>>,
    stopped: Arc<AtomicBool>,
}

impl FakeServer {
    /// Starts a server answering with `respond`, stopped when dropped.
    pub fn start(respond: impl Fn(usize, &Value) -> Reply + Send + Sync + 'static) -> io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let server = Self { address: listener.local_addr()?, received: Arc::default(), stopped: Arc::default() };
        let (received, stopped, respond) = (server.received.clone(), server.stopped.clone(), Arc::new(respond));
        thread::spawn(move || {
            for stream in listener.incoming() {
                if stopped.load(Ordering::Relaxed) {
                    break;
                }
                let (Ok(stream), received, respond) = (stream, received.clone(), respond.clone()) else { continue };
                // A client that gives up closes the connection: its thread ends with an error.
                thread::spawn(move || {
                    serve(stream, |request| {
                        let number = {
                            let mut received = received.lock().unwrap_or_else(PoisonError::into_inner);
                            received.push(request.clone());
                            received.len()
                        };
                        respond(number, &request.body)
                    })
                });
            }
        });
        Ok(server)
    }

    /// The API root to give to [`HttpChat::with_base_url`](crate::HttpChat::with_base_url).
    pub fn url(&self) -> String {
        format!("http://{}", self.address)
    }

    /// The number of requests received so far.
    pub fn requests(&self) -> usize {
        self.received().len()
    }

    /// The requests received so far.
    pub fn received(&self) -> Vec<Received> {
        self.received.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl Drop for FakeServer {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Relaxed);
        // Wakes the thread waiting for a connection.
        let _ = TcpStream::connect(self.address);
    }
}

impl fmt::Debug for FakeServer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("FakeServer").field("address", &self.address).field("requests", &self.requests()).finish_non_exhaustive()
    }
}

/// Reads one request and replies to it.
fn serve(mut stream: TcpStream, respond: impl FnOnce(&Received) -> Reply) -> io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let (mut length, mut request) = (0, Received::default());
    let mut line = String::new();
    reader.read_line(&mut line)?;
    request.path = line.split(' ').nth(1).unwrap_or_default().to_owned();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" {
            break;
        }
        match line.split_once(':') {
            Some((name, value)) if name.eq_ignore_ascii_case("content-length") => length = value.trim().parse().unwrap_or(0),
            Some((name, value)) if name.eq_ignore_ascii_case("authorization") => request.authorization = Some(value.trim().to_owned()),
            _ => {}
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    request.body = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let headers = "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\nconnection: close\r\n\r\n";
    match respond(&request) {
        Reply::Completion(content) => {
            write!(stream, "{headers}{}", json!({ "choices": [{ "message": { "content": content } }] }))
        }
        Reply::Http(status, body) => {
            write!(stream, "HTTP/1.1 {status} Status\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len())
        }
        Reply::HttpWith(status, (name, value), body) => {
            write!(
                stream,
                "HTTP/1.1 {status} Status\r\n{name}: {value}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            )
        }
        Reply::Silence => wait_for_the_end(&mut reader),
        Reply::HeadersOnly => {
            stream.write_all(headers.as_bytes())?;
            wait_for_the_end(&mut reader)
        }
        Reply::Spaces => {
            stream.write_all(headers.as_bytes())?;
            loop {
                stream.write_all(b" \n")?;
                thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

/// Holds the connection open until the client closes it.
fn wait_for_the_end(reader: &mut impl Read) -> io::Result<()> {
    io::copy(reader, &mut io::sink()).map(|_| ())
}
