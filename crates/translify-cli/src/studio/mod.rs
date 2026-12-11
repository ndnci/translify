//! `translify studio`: a local page to browse and edit the project's translations and to
//! translate text with the configured AI model.
//!
//! The server listens on 127.0.0.1 only and answers only requests addressed to it by name and
//! port, from its own page (see [`handle`]). It runs until the process is stopped (Ctrl+C).

mod http;
mod service;

use std::io::Read;
use std::process::{Command, ExitCode, Stdio};

use anyhow::Context;

pub use http::{HEADERS, MAX_BODY, PAGE, Request, Response, handle};
pub use service::{AiStatus, Entry, Group, MAX_SUGGESTIONS, Metadata, Studio, TranslateInput, TranslateResult, group_files};

use crate::project::Project;
use crate::report;

/// The port used when none is given.
pub const DEFAULT_PORT: u16 = 4983;

/// Requests answered at the same time, so that a slow AI request does not hold the page.
const WORKERS: usize = 4;

/// The options of `translify studio`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StudioOptions {
    /// The local port (default [`DEFAULT_PORT`]; 0 picks a free one).
    pub port: Option<u16>,
    /// Open the page in the default browser.
    pub open: bool,
}

impl Default for StudioOptions {
    fn default() -> Self {
        Self { port: None, open: true }
    }
}

/// Starts the studio of `project` on 127.0.0.1 and serves it until the process is stopped.
pub fn serve(project: &Project, options: StudioOptions) -> anyhow::Result<ExitCode> {
    let studio = Studio::new(&project.root, &project.config)?;
    let (server, port) = bind(options.port.unwrap_or(DEFAULT_PORT))?;
    let url = format!("http://127.0.0.1:{port}");
    report::success(format!("Studio is running at {url}"));
    report::info("Press Ctrl+C to stop the server.");
    if options.open {
        open_browser(&url);
    }
    std::thread::scope(|scope| {
        for _ in 0..WORKERS {
            scope.spawn(|| {
                while let Ok(request) = server.recv() {
                    answer(&studio, port, request);
                }
            });
        }
    });
    Ok(ExitCode::SUCCESS)
}

/// Listens on 127.0.0.1:`port`, and returns the server with the port it got.
fn bind(port: u16) -> anyhow::Result<(tiny_http::Server, u16)> {
    let server = tiny_http::Server::http(("127.0.0.1", port))
        .map_err(|error| anyhow::anyhow!("cannot listen on 127.0.0.1:{port}: {error} (choose another port with --port)"))?;
    let port = server.server_addr().to_ip().map(|address| address.port()).context("the server has no TCP address")?;
    Ok((server, port))
}

/// Reads a request, answers it with [`handle`] and sends the response.
fn answer(studio: &Studio, port: u16, mut request: tiny_http::Request) {
    let header = |name: &'static str| {
        request.headers().iter().find(|header| header.field.equiv(name)).map(|header| header.value.as_str().to_owned())
    };
    let (host, origin, content_type) = (header("Host"), header("Origin"), header("Content-Type"));
    let mut body = Vec::new();
    // At most one byte more than allowed, so that `handle` refuses a body that is too large.
    let limit = u64::try_from(MAX_BODY).unwrap_or(u64::MAX).saturating_add(1);
    if request.as_reader().take(limit).read_to_end(&mut body).is_err() {
        return;
    }
    let method = request.method().as_str().to_owned();
    let url = request.url().to_owned();
    let response = handle(
        studio,
        port,
        &Request {
            method: &method,
            url: &url,
            host: host.as_deref(),
            origin: origin.as_deref(),
            content_type: content_type.as_deref(),
            body: &body,
        },
    );
    let mut reply = tiny_http::Response::from_data(response.body).with_status_code(response.status);
    for (name, value) in [("Content-Type", response.content_type)].into_iter().chain(HEADERS) {
        if let Ok(header) = tiny_http::Header::from_bytes(name.as_bytes(), value.as_bytes()) {
            reply.add_header(header);
        }
    }
    // The client may have gone; there is nobody left to tell.
    let _ = request.respond(reply);
}

/// Opens `url` in the default browser. A system without one keeps the server usable: the URL
/// is printed anyway.
fn open_browser(url: &str) {
    let (program, args) = browser_command(url, std::env::consts::OS);
    let child = Command::new(program).args(&args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    if let Ok(mut child) = child {
        // Reaps the opener once it exits.
        std::thread::spawn(move || child.wait());
    }
}

/// The command that opens a URL on an operating system, as `std::env::consts::OS` names it.
fn browser_command(url: &str, os: &str) -> (&'static str, Vec<String>) {
    match os {
        "macos" => ("open", vec![url.to_owned()]),
        "windows" => ("cmd", vec!["/c".into(), "start".into(), String::new(), url.to_owned()]),
        _ => ("xdg-open", vec![url.to_owned()]),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::net::TcpStream;

    use super::service::tests::{project, studio};
    use super::*;

    #[test]
    fn picks_the_browser_opener_of_each_system() {
        let url = "http://127.0.0.1:4983";
        assert_eq!(browser_command(url, "linux"), ("xdg-open", vec![url.to_owned()]));
        assert_eq!(browser_command(url, "macos"), ("open", vec![url.to_owned()]));
        assert_eq!(browser_command(url, "windows"), ("cmd", vec!["/c".into(), "start".into(), String::new(), url.to_owned()]));
    }

    #[test]
    fn answers_over_tcp_with_the_security_headers() {
        let dir = project(&[("messages/en.json", "{\"a\": \"A\"}\n")]);
        let studio = studio(&dir);
        let (server, port) = bind(0).unwrap();
        assert_ne!(port, 0);
        let response = std::thread::scope(|scope| {
            scope.spawn(|| answer(&studio, port, server.recv().unwrap()));
            let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
            write!(stream, "GET /api/meta HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).unwrap();
            response
        });
        let lower = response.to_ascii_lowercase();
        assert!(response.starts_with("HTTP/1.1 200"), "{response}");
        assert!(lower.contains("content-type: application/json; charset=utf-8"), "{response}");
        assert!(lower.contains("x-content-type-options: nosniff"), "{response}");
        assert!(lower.contains("cache-control: no-store"), "{response}");
        assert!(response.ends_with(r#""ai":{"enabled":false,"provider":"openrouter","model":"test-model"}}"#), "{response}");
    }

    #[test]
    fn says_when_the_port_is_taken() {
        let (_server, port) = bind(0).unwrap();
        let Err(error) = bind(port) else { panic!("the port {port} was bound twice") };
        let message = format!("{error:#}");
        assert!(message.contains(&format!("cannot listen on 127.0.0.1:{port}")), "{message}");
    }
}
