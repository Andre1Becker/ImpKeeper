use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::contract::MAX_RESPONSE_BYTES;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequest {
    pub scheme: String,
    pub host: String,
    pub port: u16,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub timeout_ms: u64,
    pub max_response_bytes: usize,
}

impl HttpRequest {
    pub fn post(
        host: impl Into<String>,
        port: u16,
        path: impl Into<String>,
        body: Vec<u8>,
    ) -> Self {
        Self {
            scheme: "http".into(),
            host: host.into(),
            port,
            path: path.into(),
            headers: vec![("Content-Type".into(), "application/json".into())],
            body,
            timeout_ms: 0,
            max_response_bytes: MAX_RESPONSE_BYTES,
        }
    }

    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    pub fn with_timeout_ms(mut self, timeout_ms: u64) -> Self {
        self.timeout_ms = timeout_ms;
        self
    }

    pub fn header_value(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    #[serde(default)]
    pub truncated: bool,
}

impl HttpResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    pub fn body_text_lossy(&self) -> String {
        String::from_utf8_lossy(&self.body).to_string()
    }
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum TransportError {
    #[error("live provider calls are disabled in the fixture transport: {0}")]
    LiveCallsDisabled(String),
    #[error("invalid base URL")]
    InvalidBaseUrl,
    #[error("transport timed out")]
    Timeout,
    #[error("provider response exceeded size bound")]
    ResponseTooLarge,
    #[error("TLS transport error: {0}")]
    Tls(String),
    #[error("transport I/O error: {0}")]
    Io(String),
}

pub trait Transport: Send + Sync {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError>;
}

/// Fixture transport: connects only to loopback HTTP endpoints. Any non-loopback
/// host or non-http scheme is refused before a socket is opened, so default
/// tests and CI can never reach a live provider.
#[derive(Debug, Clone)]
pub struct FixtureHttpTransport {
    pub default_timeout_ms: u64,
    pub max_response_bytes: usize,
}

impl Default for FixtureHttpTransport {
    fn default() -> Self {
        Self {
            default_timeout_ms: 2_000,
            max_response_bytes: MAX_RESPONSE_BYTES,
        }
    }
}

impl FixtureHttpTransport {
    pub fn new(default_timeout_ms: u64) -> Self {
        Self {
            default_timeout_ms,
            ..Self::default()
        }
    }
}

fn is_loopback(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "localhost" | "[::1]")
}

impl Transport for FixtureHttpTransport {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        validate_request_target(request)?;
        if request.scheme != "http" || !is_loopback(&request.host) {
            return Err(TransportError::LiveCallsDisabled(format!(
                "{}://{}",
                request.scheme, request.host
            )));
        }
        let address = format!("{}:{}", request.host, request.port);
        let stream =
            TcpStream::connect(&address).map_err(|err| TransportError::Io(err.to_string()))?;
        let timeout = if request.timeout_ms == 0 {
            self.default_timeout_ms
        } else {
            request.timeout_ms
        };
        let duration = Duration::from_millis(timeout);
        stream
            .set_read_timeout(Some(duration))
            .map_err(|err| TransportError::Io(err.to_string()))?;
        stream
            .set_write_timeout(Some(duration))
            .map_err(|err| TransportError::Io(err.to_string()))?;
        let max_bytes = request.max_response_bytes.min(self.max_response_bytes);
        exchange_http(stream, request, max_bytes)
    }
}

fn is_token(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'!' | b'#'
                        | b'$'
                        | b'%'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'-'
                        | b'.'
                        | b'^'
                        | b'_'
                        | b'`'
                        | b'|'
                        | b'~'
                )
        })
}

fn valid_host(host: &str) -> bool {
    if host.is_empty() || host.len() > 253 {
        return false;
    }
    if let Some(rest) = host.strip_prefix('[') {
        let Some(inner) = rest.strip_suffix(']') else {
            return false;
        };
        return inner.parse::<std::net::Ipv6Addr>().is_ok();
    }
    if host.starts_with('.') || host.ends_with('.') || host.contains("..") {
        return false;
    }
    if !host
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
    {
        return false;
    }
    host.split('.').all(|label| {
        !label.is_empty() && !label.starts_with('-') && !label.ends_with('-') && label.len() <= 63
    })
}

/// Validate a request target before any socket is opened: scheme, host, port,
/// path and header names/values must be free of injection characters and
/// bounded in size. Shared by the fixture and the live HTTPS transports.
pub fn validate_request_target(request: &HttpRequest) -> Result<(), TransportError> {
    if request.scheme != "http" && request.scheme != "https" {
        return Err(TransportError::InvalidBaseUrl);
    }
    if !valid_host(&request.host) || request.port == 0 {
        return Err(TransportError::InvalidBaseUrl);
    }
    if !request.path.starts_with('/')
        || request.path.len() > 2048
        || request.path.bytes().any(|b| b < 0x21 || b == 0x7f)
    {
        return Err(TransportError::InvalidBaseUrl);
    }
    if request.headers.len() > 64 {
        return Err(TransportError::InvalidBaseUrl);
    }
    for (name, value) in &request.headers {
        if !is_token(name) || value.len() > 4096 || value.bytes().any(|b| b < 0x20 || b == 0x7f) {
            return Err(TransportError::InvalidBaseUrl);
        }
    }
    Ok(())
}

/// Shared HTTP/1.1 request write and response parse over any byte stream.
/// Redirects are never followed and the response body is size-bounded.
pub(crate) fn exchange_http<S: Read + Write>(
    mut stream: S,
    request: &HttpRequest,
    max_bytes: usize,
) -> Result<HttpResponse, TransportError> {
    let default_port = if request.scheme == "https" { 443 } else { 80 };
    let host_header = if request.port == default_port {
        request.host.clone()
    } else {
        format!("{}:{}", request.host, request.port)
    };
    let mut head = format!(
        "POST {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nContent-Length: {}\r\n",
        request.path,
        host_header,
        request.body.len()
    );
    for (name, value) in &request.headers {
        if name.eq_ignore_ascii_case("host")
            || name.eq_ignore_ascii_case("content-length")
            || name.eq_ignore_ascii_case("connection")
        {
            continue;
        }
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    stream
        .write_all(head.as_bytes())
        .and_then(|()| stream.write_all(&request.body))
        .and_then(|()| stream.flush())
        .map_err(|err| map_io_error(err, true))?;

    let mut reader = BufReader::new(stream);
    let mut status_line = String::new();
    reader
        .read_line(&mut status_line)
        .map_err(|err| map_io_error(err, false))?;
    if status_line.trim().is_empty() {
        return Err(TransportError::Io("empty HTTP response".into()));
    }
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| TransportError::Io("malformed HTTP status line".into()))?;

    let mut headers = Vec::new();
    loop {
        let mut line = String::new();
        let read = reader
            .read_line(&mut line)
            .map_err(|err| map_io_error(err, false))?;
        if read == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_string(), value.trim().to_string()));
        }
    }
    let content_length = headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.parse::<usize>().ok());
    let chunked = headers.iter().any(|(key, value)| {
        key.eq_ignore_ascii_case("transfer-encoding")
            && value.to_ascii_lowercase().contains("chunked")
    });

    let (body, truncated) = if chunked {
        let body = read_chunked(&mut reader, max_bytes)?;
        (body, false)
    } else if let Some(length) = content_length {
        if length > max_bytes {
            return Err(TransportError::ResponseTooLarge);
        }
        let mut body = vec![0u8; length];
        let mut filled = 0usize;
        let mut truncated = false;
        while filled < length {
            match reader.read(&mut body[filled..]) {
                Ok(0) => {
                    truncated = true;
                    break;
                }
                Ok(n) => filled += n,
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(err) => return Err(map_io_error(err, false)),
            }
        }
        body.truncate(filled);
        (body, truncated)
    } else {
        let mut body = Vec::new();
        let mut buffer = [0u8; 8192];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => {
                    if body.len() + n > max_bytes {
                        return Err(TransportError::ResponseTooLarge);
                    }
                    body.extend_from_slice(&buffer[..n]);
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(err) => return Err(map_io_error(err, false)),
            }
        }
        (body, false)
    };

    Ok(HttpResponse {
        status,
        headers,
        body,
        truncated,
    })
}

fn map_io_error(err: std::io::Error, write_side: bool) -> TransportError {
    match err.kind() {
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => TransportError::Timeout,
        std::io::ErrorKind::ConnectionRefused
        | std::io::ErrorKind::ConnectionReset
        | std::io::ErrorKind::UnexpectedEof
        | std::io::ErrorKind::BrokenPipe => TransportError::Io(format!("disconnected: {err}")),
        _ if write_side => TransportError::Io(err.to_string()),
        _ => TransportError::Io(err.to_string()),
    }
}

fn read_chunked<R: BufRead>(reader: &mut R, max_bytes: usize) -> Result<Vec<u8>, TransportError> {
    let mut body = Vec::new();
    loop {
        let mut size_line = String::new();
        let read = reader
            .read_line(&mut size_line)
            .map_err(|err| map_io_error(err, false))?;
        if read == 0 {
            break;
        }
        let size_text = size_line.trim().split(';').next().unwrap_or("");
        let size = usize::from_str_radix(size_text, 16)
            .map_err(|_| TransportError::Io("malformed chunk size".into()))?;
        if size == 0 {
            // Consume trailers until the blank line.
            loop {
                let mut trailer = String::new();
                let read = reader
                    .read_line(&mut trailer)
                    .map_err(|err| map_io_error(err, false))?;
                if read == 0 || trailer == "\r\n" || trailer == "\n" {
                    break;
                }
            }
            break;
        }
        if size > max_bytes.saturating_sub(body.len()) {
            return Err(TransportError::ResponseTooLarge);
        }
        let start = body.len();
        body.resize(start + size, 0);
        reader
            .read_exact(&mut body[start..])
            .map_err(|err| map_io_error(err, false))?;
        let mut crlf = [0u8; 2];
        reader
            .read_exact(&mut crlf)
            .map_err(|err| map_io_error(err, false))?;
    }
    Ok(body)
}

/// Split a base URL into scheme, host, port and optional path prefix.
pub fn split_base_url(base_url: &str) -> Result<(String, String, u16, String), TransportError> {
    let (scheme, rest) = base_url
        .split_once("://")
        .ok_or(TransportError::InvalidBaseUrl)?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err(TransportError::InvalidBaseUrl);
    }
    let (authority, prefix) = match rest.split_once('/') {
        Some((authority, path)) => (authority, format!("/{}", path.trim_end_matches('/'))),
        None => (rest, String::new()),
    };
    if authority.is_empty() || authority.contains('@') {
        return Err(TransportError::InvalidBaseUrl);
    }
    let default_port = if scheme == "https" { 443 } else { 80 };
    let (host, port) = if let Some(stripped) = authority.strip_prefix('[') {
        let (ipv6, tail) = stripped
            .split_once(']')
            .ok_or(TransportError::InvalidBaseUrl)?;
        let port = match tail.split_once(':') {
            Some((_, port)) => port
                .parse::<u16>()
                .map_err(|_| TransportError::InvalidBaseUrl)?,
            None => default_port,
        };
        (format!("[{ipv6}]"), port)
    } else {
        match authority.rsplit_once(':') {
            Some((host, port)) => (
                host.to_string(),
                port.parse::<u16>()
                    .map_err(|_| TransportError::InvalidBaseUrl)?,
            ),
            None => (authority.to_string(), default_port),
        }
    };
    if host.is_empty() {
        return Err(TransportError::InvalidBaseUrl);
    }
    let prefix = if prefix == "/" { String::new() } else { prefix };
    Ok((scheme, host, port, prefix))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_url_parsing_rejects_credentials_and_unknown_schemes() {
        assert_eq!(
            split_base_url("http://127.0.0.1:8080/v1").unwrap(),
            ("http".into(), "127.0.0.1".into(), 8080, "/v1".into())
        );
        assert_eq!(
            split_base_url("https://api.openai.com").unwrap(),
            ("https".into(), "api.openai.com".into(), 443, "".into())
        );
        assert_eq!(
            split_base_url("ftp://example.test"),
            Err(TransportError::InvalidBaseUrl)
        );
        assert_eq!(
            split_base_url("https://user:pass@example.test"),
            Err(TransportError::InvalidBaseUrl)
        );
    }

    #[test]
    fn fixture_transport_refuses_non_loopback_before_connecting() {
        let transport = FixtureHttpTransport::default();
        let request = HttpRequest::post("api.openai.com", 443, "/v1/responses", b"{}".to_vec());
        assert!(matches!(
            transport.send(&request),
            Err(TransportError::LiveCallsDisabled(_))
        ));
        let mut tls = HttpRequest::post("127.0.0.1", 443, "/", b"{}".to_vec());
        tls.scheme = "https".into();
        assert!(matches!(
            transport.send(&tls),
            Err(TransportError::LiveCallsDisabled(_))
        ));
    }

    fn valid_target() -> HttpRequest {
        let mut request = HttpRequest::post("example.test", 443, "/v1/chat", b"{}".to_vec());
        request.scheme = "https".into();
        request
    }

    #[test]
    fn request_target_validation_enforces_bounds() {
        assert_eq!(validate_request_target(&valid_target()), Ok(()));

        let mut scheme = valid_target();
        scheme.scheme = "ftp".into();
        assert_eq!(
            validate_request_target(&scheme),
            Err(TransportError::InvalidBaseUrl)
        );

        let mut port = valid_target();
        port.port = 0;
        assert_eq!(
            validate_request_target(&port),
            Err(TransportError::InvalidBaseUrl)
        );

        let mut host_long = valid_target();
        host_long.host = "a".repeat(254);
        assert_eq!(
            validate_request_target(&host_long),
            Err(TransportError::InvalidBaseUrl)
        );
        let mut host_253 = valid_target();
        host_253.host = format!(
            "{}.{}.{}.{}",
            "a".repeat(63),
            "b".repeat(63),
            "c".repeat(63),
            "d".repeat(61)
        );
        assert_eq!(host_253.host.len(), 253);
        assert_eq!(validate_request_target(&host_253), Ok(()));

        let mut hyphen = valid_target();
        hyphen.host = "exa-.test".into();
        assert_eq!(
            validate_request_target(&hyphen),
            Err(TransportError::InvalidBaseUrl)
        );
        let mut trailing_dot = valid_target();
        trailing_dot.host = "example.test.".into();
        assert_eq!(
            validate_request_target(&trailing_dot),
            Err(TransportError::InvalidBaseUrl)
        );

        let mut fake_ipv6 = valid_target();
        fake_ipv6.host = "[abcd]".into();
        assert_eq!(
            validate_request_target(&fake_ipv6),
            Err(TransportError::InvalidBaseUrl)
        );
        let mut valid_ipv6 = valid_target();
        valid_ipv6.host = "[::1]".into();
        assert_eq!(validate_request_target(&valid_ipv6), Ok(()));

        let mut path_ok = valid_target();
        path_ok.path = format!("/{}", "a".repeat(2047));
        assert_eq!(validate_request_target(&path_ok), Ok(()));
        let mut path_long = valid_target();
        path_long.path = format!("/{}", "a".repeat(2048));
        assert_eq!(
            validate_request_target(&path_long),
            Err(TransportError::InvalidBaseUrl)
        );

        let mut headers_ok = valid_target();
        headers_ok.headers = (0..64)
            .map(|index| (format!("X-H{index}"), "value".to_string()))
            .collect();
        assert_eq!(validate_request_target(&headers_ok), Ok(()));
        let mut headers_long = valid_target();
        headers_long.headers = (0..65)
            .map(|index| (format!("X-H{index}"), "value".to_string()))
            .collect();
        assert_eq!(
            validate_request_target(&headers_long),
            Err(TransportError::InvalidBaseUrl)
        );

        let mut name_ok = valid_target();
        name_ok.headers = vec![("A".repeat(64), "value".into())];
        assert_eq!(validate_request_target(&name_ok), Ok(()));
        let mut name_long = valid_target();
        name_long.headers = vec![("A".repeat(65), "value".into())];
        assert_eq!(
            validate_request_target(&name_long),
            Err(TransportError::InvalidBaseUrl)
        );

        let mut value_ok = valid_target();
        value_ok.headers = vec![("X-Test".into(), "v".repeat(4096))];
        assert_eq!(validate_request_target(&value_ok), Ok(()));
        let mut value_long = valid_target();
        value_long.headers = vec![("X-Test".into(), "v".repeat(4097))];
        assert_eq!(
            validate_request_target(&value_long),
            Err(TransportError::InvalidBaseUrl)
        );
    }
}
