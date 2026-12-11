// Sample translations, not English. cspell:ignore Bonjour Salut
//! The studio's HTTP API, as a function from a request to a response so that it is tested
//! without sockets. It answers only requests addressed to the local server, from its own page.

use serde::Serialize;
use serde_json::{Map, Value, json};

use super::service::{MAX_SUGGESTIONS, Studio, TranslateInput};

/// The studio's page.
pub const PAGE: &str = include_str!("studio.html");

/// The largest request body accepted, in bytes.
pub const MAX_BODY: usize = 1_000_000;

/// The headers of every response, after `Content-Type`.
pub const HEADERS: [(&str, &str); 5] = [
    ("Cache-Control", "no-store"),
    ("X-Content-Type-Options", "nosniff"),
    ("Referrer-Policy", "no-referrer"),
    ("X-Frame-Options", "DENY"),
    (
        "Content-Security-Policy",
        "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; connect-src 'self'; \
         base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
    ),
];

const JSON: &str = "application/json; charset=utf-8";
const HTML: &str = "text/html; charset=utf-8";

/// A request, as the server read it.
#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    /// `GET`, `PATCH`, …
    pub method: &'a str,
    /// The path and query, such as `/api/entries?group=a&language=fr`.
    pub url: &'a str,
    /// The `Host` header.
    pub host: Option<&'a str>,
    /// The `Origin` header.
    pub origin: Option<&'a str>,
    /// The `Content-Type` header.
    pub content_type: Option<&'a str>,
    /// The body; the server reads at most one byte more than [`MAX_BODY`].
    pub body: &'a [u8],
}

/// A response to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    /// The HTTP status.
    pub status: u16,
    /// The `Content-Type` header.
    pub content_type: &'static str,
    /// The body.
    pub body: Vec<u8>,
}

impl Response {
    fn json(status: u16, data: &impl Serialize) -> Self {
        let body = serde_json::to_vec(data).unwrap_or_else(|error| json!({ "error": error.to_string() }).to_string().into_bytes());
        Self { status, content_type: JSON, body }
    }

    fn error(status: u16, message: impl Into<String>) -> Self {
        Self::json(status, &json!({ "error": message.into() }))
    }
}

/// Answers a request to the studio listening on 127.0.0.1:`port`.
pub fn handle(studio: &Studio, port: u16, request: &Request<'_>) -> Response {
    let local = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    // A page of another site that resolves its own name to 127.0.0.1 (DNS rebinding) sends its
    // own name as Host; a page of another site calling this server sends its own Origin.
    if !request.host.is_some_and(|host| local.iter().any(|name| host.eq_ignore_ascii_case(name))) {
        return Response::error(403, format!("Forbidden: the studio only answers to http://127.0.0.1:{port}"));
    }
    if let Some(origin) = request.origin
        && !local.iter().any(|name| origin.eq_ignore_ascii_case(&format!("http://{name}")))
    {
        return Response::error(403, "Forbidden: cross-origin requests are not allowed");
    }
    if request.body.len() > MAX_BODY {
        return Response::error(413, "Request body is too large");
    }

    let (path, query) = request.url.split_once('?').unwrap_or((request.url, ""));
    let result = match (request.method, path) {
        ("GET", "/") => return Response { status: 200, content_type: HTML, body: PAGE.as_bytes().to_vec() },
        ("GET", "/api/meta") => Ok(Response::json(200, studio.metadata())),
        ("GET", "/api/entries") => entries(studio, query),
        ("PATCH", "/api/entries") => json_body(request).and_then(|body| update(studio, &body)),
        ("POST", "/api/translate") => json_body(request).and_then(|body| translate(studio, &body)),
        _ => return Response::error(404, "Not found"),
    };
    result.unwrap_or_else(|failure| failure)
}

fn entries(studio: &Studio, query: &str) -> Result<Response, Response> {
    let group = required_query(query, "group")?;
    let language = required_query(query, "language")?;
    let entries = studio.entries(&group, &language).map_err(bad_request)?;
    Ok(Response::json(200, &json!({ "entries": entries })))
}

fn update(studio: &Studio, body: &Map<String, Value>) -> Result<Response, Response> {
    studio
        .update(
            required_string(body, "group", false)?,
            required_string(body, "language", false)?,
            required_string(body, "key", false)?,
            required_string(body, "value", true)?,
        )
        .map_err(bad_request)?;
    Ok(Response::json(200, &json!({ "ok": true })))
}

fn translate(studio: &Studio, body: &Map<String, Value>) -> Result<Response, Response> {
    let input = TranslateInput {
        text: required_string(body, "text", false)?.to_owned(),
        source_language: required_string(body, "sourceLanguage", false)?.to_owned(),
        target_language: required_string(body, "targetLanguage", false)?.to_owned(),
        suggestions: body.get("suggestions").map_or(1, suggestion_count),
        candidate: body.get("candidate").and_then(Value::as_str).map(str::to_owned),
    };
    let result = studio.translate(&input).map_err(bad_request)?;
    Ok(Response::json(200, &result))
}

/// The count of suggestions asked for, as JavaScript's `Number()` reads it; 0, which the studio
/// refuses, when it is not a whole number from 1 to [`MAX_SUGGESTIONS`].
fn suggestion_count(value: &Value) -> usize {
    let number = match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse::<f64>().ok(),
        _ => None,
    };
    (1..=MAX_SUGGESTIONS).find(|count| number == Some(*count as f64)).unwrap_or(0)
}

fn bad_request(error: anyhow::Error) -> Response {
    Response::error(400, format!("{error:#}"))
}

fn json_body(request: &Request<'_>) -> Result<Map<String, Value>, Response> {
    let json = request
        .content_type
        .and_then(|value| value.split(';').next())
        .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("application/json"));
    if !json {
        return Err(Response::error(415, "Content-Type must be application/json"));
    }
    let text = std::str::from_utf8(request.body).map_err(|_| Response::error(400, "Request body must be UTF-8"))?;
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(body)) => Ok(body),
        Ok(_) => Err(Response::error(400, "Request body must be a JSON object")),
        Err(error) => Err(Response::error(400, format!("Request body is not valid JSON: {error}"))),
    }
}

fn required_string<'a>(body: &'a Map<String, Value>, key: &str, allow_empty: bool) -> Result<&'a str, Response> {
    match body.get(key).and_then(Value::as_str) {
        Some(value) if allow_empty || !value.trim().is_empty() => Ok(value),
        _ => Err(Response::error(400, format!("Invalid field: {key}"))),
    }
}

fn required_query(query: &str, key: &str) -> Result<String, Response> {
    query_parameter(query, key)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| Response::error(400, format!("Missing query parameter: {key}")))
}

/// The first value of a query parameter, decoded as `URLSearchParams` decodes it.
fn query_parameter(query: &str, key: &str) -> Option<String> {
    query
        .split('&')
        .map(|pair| pair.split_once('=').unwrap_or((pair, "")))
        .find(|(name, _)| decode(name) == key)
        .map(|(_, value)| decode(value))
}

/// Decodes `+` and `%XX` escapes; invalid escapes stay as they are, and invalid UTF-8 becomes
/// U+FFFD.
fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let hex = |position: usize| bytes.get(position).and_then(|byte| char::from(*byte).to_digit(16));
    let mut index = 0;
    while let Some(&byte) = bytes.get(index) {
        if byte == b'%'
            && let (Some(high), Some(low)) = (hex(index + 1), hex(index + 2))
        {
            out.push(u8::try_from(high * 16 + low).unwrap_or(b'%'));
            index += 3;
            continue;
        }
        out.push(if byte == b'+' { b' ' } else { byte });
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::super::service::tests::{project, studio};
    use super::*;

    const PORT: u16 = 4983;

    fn request<'a>(method: &'a str, url: &'a str, body: &'a str) -> Request<'a> {
        Request {
            method,
            url,
            host: Some("127.0.0.1:4983"),
            origin: (method != "GET").then_some("http://127.0.0.1:4983"),
            content_type: Some("application/json"),
            body: body.as_bytes(),
        }
    }

    fn json_of(response: &Response) -> Value {
        serde_json::from_slice(&response.body).unwrap()
    }

    fn sample() -> tempfile::TempDir {
        project(&[
            ("messages/en/common.json", "{\n    \"home\": { \"title\": \"Hello\" }\n}\n"),
            ("messages/fr/common.json", "{\n    \"home\": { \"title\": \"Bonjour\" }\n}\n"),
        ])
    }

    #[test]
    fn ships_the_translator_catalogue_filters_edit_action_ai_modal_and_icons() {
        for part in [
            "data-view=\"translator\"",
            "data-view=\"catalogue\"",
            "id=\"language-select\"",
            "id=\"translation-search\"",
            "id=\"ai-modal\"",
            "tabler-icon",
            "Regenerate",
        ] {
            assert!(PAGE.contains(part), "{part}");
        }
        assert!(!PAGE.contains("https://"), "the page loads nothing from the network");
    }

    #[test]
    fn serves_the_page_and_the_metadata() {
        let dir = sample();
        let studio = studio(&dir);
        let page = handle(&studio, PORT, &request("GET", "/", ""));
        assert_eq!((page.status, page.content_type), (200, HTML));
        assert_eq!(page.body, PAGE.as_bytes());

        let meta = handle(&studio, PORT, &request("GET", "/api/meta", ""));
        assert_eq!(meta.status, 200);
        assert_eq!(
            json_of(&meta),
            json!({
                "defaultLanguage": "en",
                "languages": ["en", "fr"],
                "groups": [{
                    "id": "messages/common.json",
                    "label": "messages/common",
                    "files": {"en": "messages/en/common.json", "fr": "messages/fr/common.json"}
                }],
                "ai": {"enabled": false, "provider": "openrouter", "model": "test-model"}
            })
        );
        assert_eq!(handle(&studio, PORT, &request("GET", "/favicon.ico", "")).status, 404);
        assert_eq!(handle(&studio, PORT, &request("DELETE", "/api/entries", "")).status, 404);
    }

    #[test]
    fn lists_and_saves_entries() {
        let dir = sample();
        let studio = studio(&dir);
        // The page encodes the group as `encodeURIComponent` does.
        let group = "messages/common.json".replace('/', "%2F");
        let entries = handle(&studio, PORT, &request("GET", &format!("/api/entries?group={group}&language=fr"), ""));
        assert_eq!(entries.status, 200);
        assert_eq!(
            json_of(&entries),
            json!({"entries": [{"key": "home.title", "source": "Hello", "target": "Bonjour", "missing": false}]})
        );

        let body = r#"{"group": "messages/common.json", "language": "fr", "key": "home.title", "value": "Salut"}"#;
        let saved = handle(&studio, PORT, &request("PATCH", "/api/entries", body));
        assert_eq!((saved.status, json_of(&saved)), (200, json!({"ok": true})));
        assert_eq!(
            fs::read_to_string(dir.path().join("messages/fr/common.json")).unwrap(),
            "{\n    \"home\": { \"title\": \"Salut\" }\n}\n"
        );

        let missing = handle(&studio, PORT, &request("GET", &format!("/api/entries?group={group}"), ""));
        assert_eq!((missing.status, json_of(&missing)), (400, json!({"error": "Missing query parameter: language"})));
        let invalid = handle(&studio, PORT, &request("PATCH", "/api/entries", r#"{"group": "messages/common.json", "language": "fr"}"#));
        assert_eq!((invalid.status, json_of(&invalid)), (400, json!({"error": "Invalid field: key"})));
        let outside = "../../etc/passwd".replace('/', "%2F");
        let unknown = handle(&studio, PORT, &request("GET", &format!("/api/entries?group={outside}&language=fr"), ""));
        assert_eq!((unknown.status, json_of(&unknown)), (400, json!({"error": "Unknown translation file group: ../../etc/passwd"})));
    }

    #[test]
    fn translates_through_the_ai_or_says_what_is_missing() {
        let dir = sample();
        let studio = studio(&dir);
        let body = r#"{"text": "Hello", "sourceLanguage": "en", "targetLanguage": "fr", "suggestions": 11}"#;
        let refused = handle(&studio, PORT, &request("POST", "/api/translate", body));
        assert_eq!((refused.status, json_of(&refused)), (400, json!({"error": "Suggestion count must be between 1 and 10"})));

        let body = r#"{"text": "Hello", "sourceLanguage": "en", "targetLanguage": "fr"}"#;
        let failed = handle(&studio, PORT, &request("POST", "/api/translate", body));
        assert_eq!(failed.status, 400);
        let message = json_of(&failed)["error"].as_str().unwrap().to_owned();
        assert!(message.contains("TRANSLIFY_STUDIO_TEST_UNSET_KEY"), "{message}");
    }

    #[test]
    fn answers_only_its_own_page() {
        let dir = sample();
        let studio = studio(&dir);
        let rebound = Request { host: Some("attacker.example:4983"), ..request("GET", "/api/meta", "") };
        assert_eq!(handle(&studio, PORT, &rebound).status, 403);
        let no_host = Request { host: None, ..request("GET", "/api/meta", "") };
        assert_eq!(handle(&studio, PORT, &no_host).status, 403);
        let other_port = Request { host: Some("127.0.0.1:80"), ..request("GET", "/", "") };
        assert_eq!(handle(&studio, PORT, &other_port).status, 403);
        let localhost = Request { host: Some("localhost:4983"), origin: Some("http://localhost:4983"), ..request("GET", "/api/meta", "") };
        assert_eq!(handle(&studio, PORT, &localhost).status, 200);

        let body = r#"{"group": "messages/common.json", "language": "fr", "key": "home.title", "value": "x"}"#;
        let cross_site = Request { origin: Some("https://attacker.example"), ..request("PATCH", "/api/entries", body) };
        assert_eq!(handle(&studio, PORT, &cross_site).status, 403);
        let null_origin = Request { origin: Some("null"), ..request("PATCH", "/api/entries", body) };
        assert_eq!(handle(&studio, PORT, &null_origin).status, 403);
        let form = Request { content_type: Some("text/plain"), ..request("PATCH", "/api/entries", body) };
        assert_eq!(handle(&studio, PORT, &form).status, 415);
        let large = "x".repeat(MAX_BODY + 1);
        assert_eq!(handle(&studio, PORT, &request("PATCH", "/api/entries", &large)).status, 413);
        assert_eq!(
            fs::read_to_string(dir.path().join("messages/fr/common.json")).unwrap(),
            "{\n    \"home\": { \"title\": \"Bonjour\" }\n}\n"
        );
    }

    #[test]
    fn reads_bodies_and_queries_like_the_browser_writes_them() {
        assert_eq!(query_parameter("group=a%2Fb.json&language=pt-BR", "group").as_deref(), Some("a/b.json"));
        assert_eq!(query_parameter("x=%E2%9C%93+ok&x=2", "x").as_deref(), Some("✓ ok"));
        assert_eq!(query_parameter("flag", "flag").as_deref(), Some(""));
        assert_eq!(query_parameter("a=1", "b"), None);
        assert_eq!(decode("100%"), "100%");
        assert_eq!(decode("%zz%4"), "%zz%4");
        assert_eq!(suggestion_count(&json!(3)), 3);
        assert_eq!(suggestion_count(&json!("2")), 2);
        assert_eq!(suggestion_count(&json!(2.5)), 0);
        assert_eq!(suggestion_count(&Value::Null), 0);
        let array = request("POST", "/api/translate", "[1]");
        assert_eq!(json_body(&array).unwrap_err().status, 400);
        assert!(json_body(&request("POST", "/api/translate", " ")).unwrap().is_empty());
    }
}
