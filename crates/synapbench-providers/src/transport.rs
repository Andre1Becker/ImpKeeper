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
        if request.scheme != "http" || !is_loopback(&request.host) {
            return Err(TransportError::LiveCallsDisabled(format!(
                "{}://{}",
                request.scheme, request.host
            )));
        }
        let address = format!("{}:{}", request.host, request.port);
        let mut stream =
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

        let host_header = if request.port == 80 {
            request.host.clone()
        } else {
            format!("{}:{}", request.host, request.port)
        };
        let mut head = format!(
            "{} {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nContent-Length: {}\r\n",
            "POST",
            if request.path.is_empty() {
                "/"
            } else {
                &request.path
            },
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

        let max_bytes = request.max_response_bytes.min(self.max_response_bytes);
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

fn read_chunked(
    reader: &mut BufReader<TcpStream>,
    max_bytes: usize,
) -> Result<Vec<u8>, TransportError> {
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
        if body.len() + size > max_bytes {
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
}
