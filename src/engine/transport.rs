//! The curl transport: requests with response headers and file upload.
//!
//! It keeps every protection of the historical transport in `core.rs`: curl starts with
//! `--disable`, the request and every key travel only through standard input as a curl
//! config, redirects are never followed, only HTTP and HTTPS are allowed, loopback
//! requests skip any proxy, provider key variables are removed from the child
//! environment, the response is capped and both timeouts apply. No window opens on
//! Windows. Endpoint rules come from `core::validate_endpoint`.

use super::types::{Failure, HttpMeta};
use crate::core::validate_endpoint;
use serde_json::Value;
use std::fmt;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Instant;

/// The default cap on a response body: 1 MiB, as in the historical transport.
pub const DEFAULT_MAX_RESPONSE_BYTES: usize = 1_048_576;
/// The largest file `send_upload` accepts, matching the 25 MB limit of speech to text services.
pub const MAX_UPLOAD_BYTES: u64 = 25 * 1024 * 1024;

const DEFAULT_TIMEOUT_SECONDS: u64 = 30;
const MAX_TIMEOUT_SECONDS: u64 = 300;
const MAX_REQUEST_BYTES: usize = 1_048_576;
const MAX_KEY_BYTES: usize = 4096;
/// Room for the response headers on top of the body cap while reading curl's output.
const HEADER_ALLOWANCE: usize = 65_536;

/// Environment variables that may hold a provider key. None of them reaches curl.
const KEY_VARIABLES: [&str; 14] = [
    "GROQ_API_KEY",
    "NVIDIA_API_KEY",
    "OPENROUTER_API_KEY",
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "CLOUDFLARE_API_TOKEN",
    "CLOUDFLARE_API_KEY",
    "SAMBANOVA_API_KEY",
    "COHERE_API_KEY",
    "CO_API_KEY",
    "OPENAI_API_KEY",
    "CEREBRAS_API_KEY",
    "MISTRAL_API_KEY",
    "ANTHROPIC_API_KEY",
];

/// One HTTP request: a GET, or a POST when a JSON body is given. The key is optional
/// and is sent as a bearer token; secret headers carry other credentials. Both travel
/// only through curl's standard input.
#[derive(Clone)]
pub struct Request<'a> {
    pub url: &'a str,
    pub body: Option<&'a Value>,
    pub key: Option<&'a str>,
    pub secret_headers: &'a [(&'a str, &'a str)],
    pub headers: &'a [(&'a str, &'a str)],
    pub timeout_seconds: u64,
    pub max_response_bytes: usize,
}

impl<'a> Request<'a> {
    /// A GET request with a 30 second timeout and a 1 MiB response cap.
    pub fn get(url: &'a str) -> Self {
        Request {
            url,
            body: None,
            key: None,
            secret_headers: &[],
            headers: &[],
            timeout_seconds: DEFAULT_TIMEOUT_SECONDS,
            max_response_bytes: DEFAULT_MAX_RESPONSE_BYTES,
        }
    }

    /// A POST request with a JSON body and the same defaults as `get`.
    pub fn post(url: &'a str, body: &'a Value) -> Self {
        Request {
            body: Some(body),
            ..Request::get(url)
        }
    }

    /// Sets the bearer key. `Some("")` means a key that is missing: it is accepted for
    /// loopback endpoints and refused for remote ones. `None` sends no key at all.
    pub fn with_key(mut self, key: Option<&'a str>) -> Self {
        self.key = key;
        self
    }

    /// Sets headers whose values are credentials, such as `x-goog-api-key`.
    pub fn with_secret_headers(mut self, headers: &'a [(&'a str, &'a str)]) -> Self {
        self.secret_headers = headers;
        self
    }

    /// Sets plain headers.
    pub fn with_headers(mut self, headers: &'a [(&'a str, &'a str)]) -> Self {
        self.headers = headers;
        self
    }

    /// Sets the total timeout in seconds, kept between 1 and 300.
    pub fn with_timeout(mut self, seconds: u64) -> Self {
        self.timeout_seconds = seconds;
        self
    }

    /// Sets the cap on the response body in bytes.
    pub fn with_max_response_bytes(mut self, bytes: usize) -> Self {
        self.max_response_bytes = bytes;
        self
    }
}

impl fmt::Debug for Request<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Request")
            .field("url", &self.url)
            .field("post", &self.body.is_some())
            .field("has_key", &self.key.is_some_and(|key| !key.is_empty()))
            .field("secret_headers", &self.secret_headers.len())
            .field("headers", &self.headers.len())
            .field("timeout_seconds", &self.timeout_seconds)
            .finish()
    }
}

/// A multipart form upload: one file field plus any number of text fields.
#[derive(Clone)]
pub struct Upload<'a> {
    pub url: &'a str,
    pub key: Option<&'a str>,
    pub secret_headers: &'a [(&'a str, &'a str)],
    pub headers: &'a [(&'a str, &'a str)],
    pub file_field: &'a str,
    pub file_path: &'a Path,
    pub file_name: &'a str,
    pub content_type: &'a str,
    pub fields: &'a [(&'a str, &'a str)],
    pub timeout_seconds: u64,
    pub max_response_bytes: usize,
}

impl<'a> Upload<'a> {
    /// An upload of the file at `file_path` as form field `file_field`, announced to the
    /// service as `file_name`. The content type starts as `application/octet-stream`.
    pub fn new(url: &'a str, file_field: &'a str, file_path: &'a Path, file_name: &'a str) -> Self {
        Upload {
            url,
            key: None,
            secret_headers: &[],
            headers: &[],
            file_field,
            file_path,
            file_name,
            content_type: "application/octet-stream",
            fields: &[],
            timeout_seconds: DEFAULT_TIMEOUT_SECONDS,
            max_response_bytes: DEFAULT_MAX_RESPONSE_BYTES,
        }
    }

    /// Sets the bearer key, with the same meaning as `Request::with_key`.
    pub fn with_key(mut self, key: Option<&'a str>) -> Self {
        self.key = key;
        self
    }

    /// Sets headers whose values are credentials.
    pub fn with_secret_headers(mut self, headers: &'a [(&'a str, &'a str)]) -> Self {
        self.secret_headers = headers;
        self
    }

    /// Sets plain headers.
    pub fn with_headers(mut self, headers: &'a [(&'a str, &'a str)]) -> Self {
        self.headers = headers;
        self
    }

    /// Sets the media type announced for the file, for example `audio/wav`.
    pub fn with_content_type(mut self, content_type: &'a str) -> Self {
        self.content_type = content_type;
        self
    }

    /// Sets the extra text fields of the form, as name and value pairs.
    pub fn with_fields(mut self, fields: &'a [(&'a str, &'a str)]) -> Self {
        self.fields = fields;
        self
    }

    /// Sets the total timeout in seconds, kept between 1 and 300.
    pub fn with_timeout(mut self, seconds: u64) -> Self {
        self.timeout_seconds = seconds;
        self
    }

    /// Sets the cap on the response body in bytes.
    pub fn with_max_response_bytes(mut self, bytes: usize) -> Self {
        self.max_response_bytes = bytes;
        self
    }
}

impl fmt::Debug for Upload<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Upload")
            .field("url", &self.url)
            .field("has_key", &self.key.is_some_and(|key| !key.is_empty()))
            .field("file_field", &self.file_field)
            .field("file_name", &self.file_name)
            .field("fields", &self.fields.len())
            .finish()
    }
}

/// A finished HTTP exchange. An error status is a normal reply, not a failure.
#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    pub meta: HttpMeta,
    pub body: Vec<u8>,
}

impl Reply {
    /// The body as text, with invalid UTF-8 replaced.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// The body as JSON, or `None` when it is not valid JSON.
    pub fn json(&self) -> Option<Value> {
        serde_json::from_slice(&self.body).ok()
    }
}

/// Sends one GET or JSON POST request through curl.
pub fn send(request: &Request<'_>) -> Result<Reply, Failure> {
    let loopback = endpoint_is_loopback(request.url)?;
    let mut config = common_config(
        request.url,
        loopback,
        request.key,
        request.secret_headers,
        request.headers,
    )?;
    if let Some(body) = request.body {
        let text = body.to_string();
        if text.len() > MAX_REQUEST_BYTES {
            return Err(Failure::RequestRejected(
                "The request is larger than the 1 MiB limit.".into(),
            ));
        }
        config.push_str("request = \"POST\"\nheader = \"Content-Type: application/json\"\n");
        config.push_str(&format!("data-binary = {}\n", quote(&text)));
    }
    run(
        &config,
        loopback,
        request.timeout_seconds,
        request.max_response_bytes,
    )
}

/// Sends a multipart form upload through curl: one file field and the extra text fields.
pub fn send_upload(upload: &Upload<'_>) -> Result<Reply, Failure> {
    let loopback = endpoint_is_loopback(upload.url)?;
    let rejected = |text: &str| Failure::RequestRejected(text.into());
    if !is_token(upload.file_field) || upload.fields.iter().any(|(name, _)| !is_token(name)) {
        return Err(rejected("A form field name is not valid."));
    }
    if upload.file_name.is_empty()
        || !upload
            .file_name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._- ".contains(&byte))
        || upload.content_type.is_empty()
        || !upload
            .content_type
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"/.+-".contains(&byte))
    {
        return Err(rejected("The file name or content type is not valid."));
    }
    let path = upload.file_path.to_string_lossy().replace('\\', "/");
    if path.is_empty() || path.chars().any(|ch| ch.is_control() || ch == '"') {
        return Err(rejected("The file path is not valid."));
    }
    let size = std::fs::metadata(upload.file_path)
        .map_err(|_| rejected("The file to upload could not be read."))?
        .len();
    if size > MAX_UPLOAD_BYTES {
        return Err(rejected("The file is larger than the 25 MB upload limit."));
    }
    let mut config = common_config(
        upload.url,
        loopback,
        upload.key,
        upload.secret_headers,
        upload.headers,
    )?;
    config.push_str("request = \"POST\"\nheader = \"Expect:\"\n");
    config.push_str(&format!(
        "form = {}\n",
        quote(&format!(
            "{}=@\"{}\";filename=\"{}\";type={}",
            upload.file_field, path, upload.file_name, upload.content_type
        ))
    ));
    for (name, value) in upload.fields {
        config.push_str(&format!(
            "form-string = {}\n",
            quote(&format!("{name}={value}"))
        ));
    }
    run(
        &config,
        loopback,
        upload.timeout_seconds,
        upload.max_response_bytes,
    )
}

fn endpoint_is_loopback(url: &str) -> Result<bool, Failure> {
    validate_endpoint(url).map_err(Failure::Transport)
}

/// Quotes a value for a curl config file.
fn quote(value: &str) -> String {
    let mut quoted = String::from("\"");
    for character in value.chars() {
        match character {
            '\\' => quoted.push_str("\\\\"),
            '"' => quoted.push_str("\\\""),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            '\u{000b}' => quoted.push_str("\\v"),
            other => quoted.push(other),
        }
    }
    quoted.push('"');
    quoted
}

/// True for a header or form field name: letters, digits, hyphen and underscore.
fn is_token(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

/// True for a credential value that is safe to place in a config line.
fn is_secret(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_KEY_BYTES
        && value.is_ascii()
        && !value
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control())
}

/// The config lines shared by every request: the URL, the bearer key and the headers.
fn common_config(
    url: &str,
    loopback: bool,
    key: Option<&str>,
    secret_headers: &[(&str, &str)],
    headers: &[(&str, &str)],
) -> Result<String, Failure> {
    let mut config = format!("url = {}\n", quote(url));
    match key {
        None => {}
        Some("") if loopback => {}
        Some(key) if is_secret(key) => config.push_str(&format!(
            "header = {}\n",
            quote(&format!("Authorization: Bearer {key}"))
        )),
        Some(_) => return Err(Failure::Unauthorized),
    }
    for (name, value) in secret_headers {
        if !is_secret(value) {
            return Err(Failure::Unauthorized);
        }
        config.push_str(&plain_header(name, value)?);
    }
    for (name, value) in headers {
        if value.chars().any(char::is_control) || !value.is_ascii() {
            return Err(Failure::RequestRejected(
                "A header value is not valid.".into(),
            ));
        }
        config.push_str(&plain_header(name, value)?);
    }
    Ok(config)
}

fn plain_header(name: &str, value: &str) -> Result<String, Failure> {
    if !is_token(name) {
        return Err(Failure::RequestRejected(
            "A header name is not valid.".into(),
        ));
    }
    Ok(format!("header = {}\n", quote(&format!("{name}: {value}"))))
}

/// The curl command line. It holds no URL, key, header or body: all of those are in the
/// config that goes through standard input.
fn curl_arguments(loopback: bool, timeout_seconds: u64, max_response_bytes: usize) -> Vec<String> {
    let timeout = timeout_seconds.clamp(1, MAX_TIMEOUT_SECONDS);
    let mut arguments: Vec<String> = [
        "--disable",
        "--config",
        "-",
        "--silent",
        "--no-location",
        "--globoff",
        "--proto",
        "=http,https",
    ]
    .iter()
    .map(|argument| (*argument).to_owned())
    .collect();
    if loopback {
        arguments.extend(["--noproxy".to_owned(), "*".to_owned()]);
    }
    arguments.extend([
        "--max-time".to_owned(),
        timeout.to_string(),
        "--connect-timeout".to_owned(),
        timeout.min(20).to_string(),
        "--max-filesize".to_owned(),
        max_response_bytes.to_string(),
        "--dump-header".to_owned(),
        "-".to_owned(),
    ]);
    arguments
}

fn run(
    config: &str,
    loopback: bool,
    timeout_seconds: u64,
    max_response_bytes: usize,
) -> Result<Reply, Failure> {
    let started = Instant::now();
    let mut command = Command::new(if cfg!(windows) { "curl.exe" } else { "curl" });
    command
        .args(curl_arguments(
            loopback,
            timeout_seconds,
            max_response_bytes,
        ))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for variable in KEY_VARIABLES {
        command.env_remove(variable);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: no console window flashes up when the app runs curl.
        command.creation_flags(0x0800_0000);
    }
    let mut child = command.spawn().map_err(|_| {
        Failure::Transport(
            "Cannot start curl; install curl and make sure it is on the PATH.".into(),
        )
    })?;
    let (Some(mut input), Some(output_pipe)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(Failure::Transport(
            "Cannot open curl's input or output.".into(),
        ));
    };
    if input.write_all(config.as_bytes()).is_err() {
        let _ = child.kill();
        let _ = child.wait();
        return Err(Failure::Transport(
            "Could not send the request to curl.".into(),
        ));
    }
    drop(input);
    let read_limit = max_response_bytes.saturating_add(HEADER_ALLOWANCE);
    let mut output = Vec::new();
    let read_result = output_pipe
        .take(read_limit as u64 + 1)
        .read_to_end(&mut output);
    if read_result.is_err() || output.len() > read_limit {
        let _ = child.kill();
        let _ = child.wait();
        return Err(Failure::Transport(
            "The reply failed or was larger than the allowed limit.".into(),
        ));
    }
    let exit = child
        .wait()
        .map_err(|_| Failure::Transport("Cannot wait for curl.".into()))?;
    if !exit.success() {
        return Err(match exit.code() {
            Some(28) => Failure::Timeout,
            Some(6) => Failure::Transport("The service's address could not be found.".into()),
            Some(7) => Failure::Transport("The service could not be reached.".into()),
            Some(35 | 51 | 58 | 59 | 60 | 77 | 83) => {
                Failure::Transport("The secure connection to the service failed.".into())
            }
            Some(63) => Failure::Transport("The reply was larger than the allowed limit.".into()),
            _ => Failure::Transport("The request failed; check the connection and curl.".into()),
        });
    }
    let (status, headers, body) = split_reply(&output)?;
    if body.len() > max_response_bytes {
        return Err(Failure::Transport(
            "The reply was larger than the allowed limit.".into(),
        ));
    }
    Ok(Reply {
        meta: HttpMeta {
            status,
            headers,
            elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
        },
        body: body.to_vec(),
    })
}

type Headers = Vec<(String, String)>;

/// Splits curl's output into the final status, the lower-cased headers and the body.
/// Interim blocks (100 Continue, a proxy's connection answer) are skipped.
fn split_reply(output: &[u8]) -> Result<(u16, Headers, &[u8]), Failure> {
    let broken = || Failure::Transport("The reply from the service could not be read.".into());
    let mut rest = output;
    loop {
        let end = rest
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .ok_or_else(broken)?;
        let block = String::from_utf8_lossy(&rest[..end]).into_owned();
        let after = &rest[end + 4..];
        let mut lines = block.split("\r\n");
        let status_line = lines.next().ok_or_else(broken)?;
        let mut parts = status_line.splitn(3, ' ');
        let version = parts.next().unwrap_or("");
        let status = parts
            .next()
            .and_then(|text| text.trim().parse::<u16>().ok())
            .filter(|status| (100..=599).contains(status))
            .ok_or_else(broken)?;
        if !version.starts_with("HTTP/") {
            return Err(broken());
        }
        let reason = parts.next().unwrap_or("").trim().to_ascii_lowercase();
        let interim = (100..200).contains(&status) || reason == "connection established";
        if interim && after.starts_with(b"HTTP/") {
            rest = after;
            continue;
        }
        let headers = lines
            .filter(|line| !line.starts_with([' ', '\t']))
            .filter_map(|line| {
                let (name, value) = line.split_once(':')?;
                let name = name.trim().to_ascii_lowercase();
                (!name.is_empty()).then(|| (name, value.trim().to_owned()))
            })
            .collect();
        return Ok((status, headers, after));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::net::{TcpListener, TcpStream};
    use std::thread::{self, JoinHandle};
    use std::time::Duration;

    /// Reads one HTTP request: the head and then the body, as long as Content-Length says.
    fn read_request(stream: &mut TcpStream) -> Vec<u8> {
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut received = Vec::new();
        let mut buffer = [0u8; 4096];
        let body_start = loop {
            let count = stream.read(&mut buffer).unwrap();
            assert_ne!(count, 0);
            received.extend_from_slice(&buffer[..count]);
            if let Some(position) = received.windows(4).position(|window| window == b"\r\n\r\n") {
                break position + 4;
            }
            assert!(received.len() < 65536);
        };
        let head = String::from_utf8_lossy(&received[..body_start]).into_owned();
        let length = head
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().unwrap())
            })
            .unwrap_or(0);
        while received.len() < body_start + length {
            let count = stream.read(&mut buffer).unwrap();
            assert_ne!(count, 0);
            received.extend_from_slice(&buffer[..count]);
        }
        received
    }

    /// Serves one canned response on a loopback port and returns the request it saw.
    fn serve(response: Vec<u8>) -> (String, JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let received = read_request(&mut stream);
            let _ = stream.write_all(&response);
            String::from_utf8_lossy(&received).into_owned()
        });
        (format!("http://{address}"), handle)
    }

    fn ok_response(extra_headers: &str, body: &str) -> Vec<u8> {
        format!(
            "HTTP/1.1 200 OK\r\n{extra_headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .into_bytes()
    }

    #[test]
    fn get_returns_status_lower_cased_headers_body_and_elapsed_time() {
        let (base, server) = serve(ok_response(
            "X-RateLimit-Remaining-Requests: 7\r\nRetry-After: 3\r\nContent-Type: application/json\r\n",
            "{\"data\":[]}",
        ));
        let reply = send(&Request::get(&format!("{base}/v1/models")).with_timeout(5)).unwrap();
        let seen = server.join().unwrap();
        assert!(seen.starts_with("GET /v1/models HTTP/1.1\r\n"));
        assert!(!seen.to_lowercase().contains("authorization:"));
        assert!(!seen.to_lowercase().contains("content-type:"));
        assert_eq!(reply.meta.status, 200);
        assert_eq!(
            reply.meta.header("x-ratelimit-remaining-requests"),
            Some("7")
        );
        assert_eq!(reply.meta.header("Retry-After"), Some("3"));
        assert!(reply
            .meta
            .headers
            .iter()
            .all(|(name, _)| *name == name.to_ascii_lowercase()));
        assert_eq!(reply.json().unwrap(), json!({"data": []}));
        assert!(reply.meta.elapsed_ms > 0.0);
    }

    #[test]
    fn post_sends_exact_json_bearer_key_and_extra_headers() {
        let (base, server) = serve(ok_response("", "{}"));
        let body = json!({"q": "quotes \" and newline\n and slash \\", "n": 1});
        let secret = [("x-api-secret", "secret-value-123")];
        let plain = [("X-Study-Coach", "test")];
        let reply = send(
            &Request::post(&format!("{base}/chat"), &body)
                .with_key(Some("test-key-123"))
                .with_secret_headers(&secret)
                .with_headers(&plain)
                .with_timeout(5),
        )
        .unwrap();
        let seen = server.join().unwrap();
        assert_eq!(reply.meta.status, 200);
        assert!(seen.starts_with("POST /chat HTTP/1.1\r\n"));
        assert!(seen.contains("Authorization: Bearer test-key-123\r\n"));
        assert!(seen.contains("Content-Type: application/json\r\n"));
        assert!(seen.contains("x-api-secret: secret-value-123\r\n"));
        assert!(seen.contains("X-Study-Coach: test\r\n"));
        assert!(seen.ends_with(&body.to_string()));
    }

    #[test]
    fn key_and_request_travel_through_the_config_never_the_arguments() {
        let config = common_config(
            "http://127.0.0.1:9/chat",
            true,
            Some("test-key-123"),
            &[("x-api-secret", "secret-value-123")],
            &[],
        )
        .unwrap();
        assert!(config.contains("Bearer test-key-123"));
        assert!(config.contains("secret-value-123"));
        for loopback in [true, false] {
            let arguments = curl_arguments(loopback, 30, 1000).join(" ");
            for forbidden in [
                "test-key-123",
                "secret-value-123",
                "127.0.0.1",
                "private question",
                "Bearer",
            ] {
                assert!(!arguments.contains(forbidden), "{forbidden} in {arguments}");
            }
            assert!(arguments.starts_with("--disable --config - "));
            assert!(arguments.contains("--no-location"));
            assert!(arguments.contains("--proto =http,https"));
            assert_eq!(arguments.contains("--noproxy *"), loopback);
        }
    }

    #[test]
    fn an_error_status_is_a_normal_reply() {
        let body = "{\"error\":{\"message\":\"slow down\"}}";
        let (base, server) = serve(
            format!(
                "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 12\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .into_bytes(),
        );
        let reply = send(&Request::get(&format!("{base}/x")).with_timeout(5)).unwrap();
        server.join().unwrap();
        assert_eq!(reply.meta.status, 429);
        assert_eq!(reply.meta.header("retry-after"), Some("12"));
        assert_eq!(reply.text(), body);
    }

    #[test]
    fn redirects_are_not_followed() {
        let destination = TcpListener::bind("127.0.0.1:0").unwrap();
        destination.set_nonblocking(true).unwrap();
        let target = destination.local_addr().unwrap();
        let (base, server) = serve(
            format!(
                "HTTP/1.1 302 Found\r\nLocation: http://{target}/stolen\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            )
            .into_bytes(),
        );
        let reply =
            send(&Request::get(&format!("{base}/x")).with_key(Some("test-key-123"))).unwrap();
        server.join().unwrap();
        assert_eq!(reply.meta.status, 302);
        assert!(reply.body.is_empty());
        assert_eq!(
            destination.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }

    #[test]
    fn a_body_over_the_cap_with_a_declared_length_is_refused() {
        let (base, server) = serve(ok_response("", &"a".repeat(5000)));
        let result = send(&Request::get(&format!("{base}/x")).with_max_response_bytes(1000));
        server.join().unwrap();
        assert!(matches!(result, Err(Failure::Transport(_))), "{result:?}");
    }

    #[test]
    fn a_body_over_the_cap_without_a_declared_length_is_refused() {
        let body = "b".repeat(200_000);
        let (base, server) =
            serve(format!("HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{body}").into_bytes());
        let result = send(&Request::get(&format!("{base}/x")).with_max_response_bytes(1000));
        server.join().unwrap();
        assert!(matches!(result, Err(Failure::Transport(_))), "{result:?}");
    }

    #[test]
    fn a_body_at_the_cap_is_returned() {
        let (base, server) = serve(ok_response("", &"c".repeat(1000)));
        let reply =
            send(&Request::get(&format!("{base}/x")).with_max_response_bytes(1000)).unwrap();
        server.join().unwrap();
        assert_eq!(reply.body.len(), 1000);
    }

    #[test]
    fn a_silent_server_ends_in_a_timeout() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (_stream, _) = listener.accept().unwrap();
            thread::sleep(Duration::from_millis(2500));
        });
        let started = Instant::now();
        let result = send(&Request::get(&format!("http://{address}/x")).with_timeout(1));
        assert_eq!(result.unwrap_err(), Failure::Timeout);
        assert!(started.elapsed() < Duration::from_secs(2));
        server.join().unwrap();
    }

    #[test]
    fn a_closed_port_is_a_transport_failure() {
        let address = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let result = send(&Request::get(&format!("http://{address}/x")).with_timeout(2));
        assert!(matches!(result, Err(Failure::Transport(_))), "{result:?}");
    }

    #[test]
    fn endpoint_rules_come_from_the_core_validator() {
        for url in [
            "http://example.com/v1",
            "https://user:pass@example.com/v1",
            "https://example.com/v1?key=1",
            "ftp://example.com/",
        ] {
            let result = send(&Request::get(url));
            assert!(
                matches!(result, Err(Failure::Transport(_))),
                "{url}: {result:?}"
            );
        }
    }

    #[test]
    fn keys_and_headers_are_checked_before_curl_starts() {
        let remote = "https://api.example.com/v1/chat";
        assert_eq!(
            send(&Request::get(remote).with_key(Some(""))).unwrap_err(),
            Failure::Unauthorized
        );
        assert_eq!(
            send(&Request::get(remote).with_key(Some("bad key"))).unwrap_err(),
            Failure::Unauthorized
        );
        assert_eq!(
            send(&Request::get(remote).with_key(Some("line\nbreak"))).unwrap_err(),
            Failure::Unauthorized
        );
        let bad_secret = [("x-secret", "has space")];
        assert_eq!(
            send(&Request::get(remote).with_secret_headers(&bad_secret)).unwrap_err(),
            Failure::Unauthorized
        );
        let bad_name = [("bad name", "value")];
        assert!(matches!(
            send(&Request::get(remote).with_headers(&bad_name)),
            Err(Failure::RequestRejected(_))
        ));
        let bad_value = [("x-note", "a\r\nInjected: yes")];
        assert!(matches!(
            send(&Request::get(remote).with_headers(&bad_value)),
            Err(Failure::RequestRejected(_))
        ));
    }

    #[test]
    fn an_empty_key_is_allowed_for_loopback_and_sends_no_authorization() {
        let (base, server) = serve(ok_response("", "{}"));
        send(&Request::get(&format!("{base}/x")).with_key(Some(""))).unwrap();
        let seen = server.join().unwrap();
        assert!(!seen.to_lowercase().contains("authorization:"));
    }

    #[test]
    fn interim_and_proxy_blocks_are_skipped_when_reading_headers() {
        let raw = b"HTTP/1.1 200 Connection established\r\n\r\nHTTP/1.1 100 Continue\r\n\r\nHTTP/2 201 \r\nX-One: 1\r\nx-two:  two \r\n\r\nHTTP/1.1 body that looks like a head";
        let (status, headers, body) = split_reply(raw).unwrap();
        assert_eq!(status, 201);
        assert_eq!(
            headers,
            vec![
                ("x-one".to_owned(), "1".to_owned()),
                ("x-two".to_owned(), "two".to_owned())
            ]
        );
        assert_eq!(body, b"HTTP/1.1 body that looks like a head");
        assert!(split_reply(b"not http at all").is_err());
        assert!(split_reply(b"HTTP/1.1 abc OK\r\n\r\n").is_err());
        assert!(split_reply(b"HTTP/1.1 200 OK\r\nX: 1").is_err());
    }

    #[test]
    fn a_debug_print_never_shows_a_key() {
        let secret = [("x-api-secret", "secret-value-123")];
        let request = Request::get("https://api.example.com/v1")
            .with_key(Some("test-key-123"))
            .with_secret_headers(&secret);
        let text = format!("{request:?}");
        assert!(!text.contains("test-key-123") && !text.contains("secret-value-123"));
        let path = Path::new("clip.wav");
        let upload = Upload::new("https://api.example.com/v1", "file", path, "clip.wav")
            .with_key(Some("test-key-123"));
        assert!(!format!("{upload:?}").contains("test-key-123"));
    }

    #[test]
    fn upload_sends_one_file_and_the_text_fields_as_a_multipart_form() {
        let path =
            std::env::temp_dir().join(format!("study-coach-upload-{}.bin", std::process::id()));
        let bytes: Vec<u8> = vec![b'R', b'I', b'F', b'F', 0, 1, 2, 255, b'e', b'n', b'd'];
        std::fs::write(&path, &bytes).unwrap();
        let (base, server) = serve(ok_response("", "{\"text\":\"hello\"}"));
        let fields = [
            ("model", "whisper-large-v3"),
            ("language", "en"),
            ("note", "a \"quoted\"; value"),
        ];
        let reply = send_upload(
            &Upload::new(
                &format!("{base}/audio/transcriptions"),
                "file",
                &path,
                "clip.wav",
            )
            .with_key(Some("test-key-123"))
            .with_content_type("audio/wav")
            .with_fields(&fields)
            .with_timeout(5),
        )
        .unwrap();
        let seen = server.join().unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(reply.json().unwrap()["text"], "hello");
        assert!(seen.starts_with("POST /audio/transcriptions HTTP/1.1\r\n"));
        assert!(seen.contains("Authorization: Bearer test-key-123\r\n"));
        assert!(seen.contains("Content-Type: multipart/form-data; boundary="));
        assert!(seen.contains("name=\"file\"; filename=\"clip.wav\""));
        assert!(seen.contains("Content-Type: audio/wav"));
        assert!(seen.contains("name=\"model\"\r\n\r\nwhisper-large-v3"));
        assert!(seen.contains("name=\"language\"\r\n\r\nen"));
        assert!(seen.contains("a \"quoted\"; value"));
        assert!(seen.contains(&String::from_utf8_lossy(&bytes).into_owned()));
        assert_eq!(seen.matches("filename=").count(), 1);
    }

    #[test]
    fn upload_refuses_bad_names_missing_files_and_oversize_files() {
        let missing = Path::new("definitely-not-here.wav");
        let url = "http://127.0.0.1:9/x";
        assert!(matches!(
            send_upload(&Upload::new(url, "file", missing, "clip.wav")),
            Err(Failure::RequestRejected(_))
        ));
        let here = std::env::current_exe().unwrap();
        for (field, name, kind) in [
            ("bad field", "clip.wav", "audio/wav"),
            ("file", "bad\"name.wav", "audio/wav"),
            ("file", "clip.wav", "audio/wav;x=y"),
            ("file", "", "audio/wav"),
        ] {
            let result = send_upload(&Upload::new(url, field, &here, name).with_content_type(kind));
            assert!(
                matches!(result, Err(Failure::RequestRejected(_))),
                "{field} {name} {kind}"
            );
        }
        let bad_field = [("a=b", "x")];
        assert!(matches!(
            send_upload(&Upload::new(url, "file", &here, "clip.wav").with_fields(&bad_field)),
            Err(Failure::RequestRejected(_))
        ));
        let big = std::env::temp_dir().join(format!("study-coach-big-{}.bin", std::process::id()));
        let file = std::fs::File::create(&big).unwrap();
        file.set_len(MAX_UPLOAD_BYTES + 1).unwrap();
        drop(file);
        let result = send_upload(&Upload::new(url, "file", &big, "clip.wav"));
        std::fs::remove_file(&big).unwrap();
        assert!(matches!(result, Err(Failure::RequestRejected(_))));
    }
}
