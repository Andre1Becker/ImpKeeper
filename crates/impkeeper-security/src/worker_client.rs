//! The worker node's side of pairing (ADR 0173, ADR 0175): one HTTPS request
//! over a connection that trusts exactly one certificate fingerprint. Names,
//! validity dates and issuers are not consulted; the pin replaces them.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme};
use sha2::{Digest, Sha256};
use thiserror::Error;

/// Longest wait for one connect, read or write.
const TIMEOUT: Duration = Duration::from_secs(10);
/// Longest time for one whole request, however slowly the peer sends.
const DEADLINE: Duration = Duration::from_secs(30);
const MAX_RESPONSE_BYTES: u64 = 16 * 1024;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum WorkerClientError {
    #[error("server certificate does not match the pinned fingerprint")]
    CertificateMismatch,
    #[error("connection to the server failed")]
    Connection,
    #[error("unexpected server response")]
    Response,
}

/// A validated `https://` origin.
#[derive(Debug, Clone)]
pub struct WorkerServer {
    /// Host name or address without brackets.
    pub host: String,
    pub port: u16,
    /// `host[:port]` as sent in the `Host` header.
    pub authority: String,
}

#[derive(Debug)]
struct PinnedCertificate {
    /// `None` accepts any certificate, only to show its fingerprint.
    pin: Option<String>,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for PinnedCertificate {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        match &self.pin {
            Some(pin) if *pin != fingerprint(end_entity.as_ref()) => {
                Err(rustls::Error::InvalidCertificate(
                    rustls::CertificateError::ApplicationVerificationFailure,
                ))
            }
            _ => Ok(ServerCertVerified::assertion()),
        }
    }

    // The handshake signature still proves possession of the private key.
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

fn fingerprint(der: &[u8]) -> String {
    hex::encode(Sha256::digest(der))
}

#[allow(deprecated)] // ring is the pinned provider, as in `certificate`
fn ring_provider() -> CryptoProvider {
    rustls::crypto::ring::default_provider()
}

/// Time left for one socket operation, or an error once `deadline` passed.
fn remaining(deadline: Instant) -> std::io::Result<Duration> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(std::io::ErrorKind::TimedOut.into());
    }
    Ok(left.min(TIMEOUT))
}

/// A socket whose reads and writes all end by one deadline.
struct DeadlineStream {
    socket: TcpStream,
    deadline: Instant,
}

impl Read for DeadlineStream {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        self.socket
            .set_read_timeout(Some(remaining(self.deadline)?))?;
        self.socket.read(buffer)
    }
}

impl Write for DeadlineStream {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        self.socket
            .set_write_timeout(Some(remaining(self.deadline)?))?;
        self.socket.write(buffer)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.socket.flush()
    }
}

/// The first address of the host that accepts within the deadline.
fn open_socket(server: &WorkerServer, deadline: Instant) -> Option<TcpStream> {
    (server.host.as_str(), server.port)
        .to_socket_addrs()
        .ok()?
        .find_map(|address| TcpStream::connect_timeout(&address, remaining(deadline).ok()?).ok())
}

/// Completes the handshake; no application data is sent.
fn connect(
    server: &WorkerServer,
    pin: Option<&str>,
) -> Result<(ClientConnection, DeadlineStream), WorkerClientError> {
    let provider = Arc::new(ring_provider());
    let verifier = Arc::new(PinnedCertificate {
        pin: pin.map(str::to_string),
        provider: Arc::clone(&provider),
    });
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|_| WorkerClientError::Connection)?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    let name =
        ServerName::try_from(server.host.clone()).map_err(|_| WorkerClientError::Connection)?;
    let mut connection =
        ClientConnection::new(Arc::new(config), name).map_err(|_| WorkerClientError::Connection)?;
    let deadline = Instant::now() + DEADLINE;
    let mut socket = DeadlineStream {
        socket: open_socket(server, deadline).ok_or(WorkerClientError::Connection)?,
        deadline,
    };
    while connection.is_handshaking() {
        connection.complete_io(&mut socket).map_err(|error| {
            match error
                .get_ref()
                .and_then(|inner| inner.downcast_ref::<rustls::Error>())
            {
                Some(rustls::Error::InvalidCertificate(_)) => {
                    WorkerClientError::CertificateMismatch
                }
                _ => WorkerClientError::Connection,
            }
        })?;
    }
    Ok((connection, socket))
}

/// SHA-256 of the certificate the server presents, for the operator to
/// compare.
pub fn server_fingerprint(server: &WorkerServer) -> Result<String, WorkerClientError> {
    let (mut connection, mut socket) = connect(server, None)?;
    let der = connection
        .peer_certificates()
        .and_then(<[_]>::first)
        .ok_or(WorkerClientError::Connection)?;
    let shown = fingerprint(der.as_ref());
    connection.send_close_notify();
    let _ = connection.complete_io(&mut socket);
    Ok(shown)
}

/// `POST` to the pinned server. `headers` must hold no line breaks.
pub fn pinned_post(
    server: &WorkerServer,
    pin: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> Result<(u16, Vec<u8>), WorkerClientError> {
    let (connection, socket) = connect(server, Some(pin))?;
    let mut stream = rustls::StreamOwned::new(connection, socket);
    let mut head = format!("POST {path} HTTP/1.1\r\nHost: {}\r\n", server.authority);
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str(&format!(
        "Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    ));
    stream
        .write_all(head.as_bytes())
        .and_then(|()| stream.write_all(body))
        .and_then(|()| stream.flush())
        .map_err(|_| WorkerClientError::Connection)?;
    let mut raw = Vec::new();
    // The server closes without a TLS close notification, which reads as an
    // error after the whole response arrived; the length check below decides.
    let _ = stream.take(MAX_RESPONSE_BYTES).read_to_end(&mut raw);
    parse_response(&raw).ok_or(WorkerClientError::Response)
}

fn parse_response(raw: &[u8]) -> Option<(u16, Vec<u8>)> {
    let end = raw.windows(4).position(|window| window == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&raw[..end]).ok()?;
    let status = head.split_whitespace().nth(1)?.parse().ok()?;
    let length: usize = head
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))?
        .1
        .trim()
        .parse()
        .ok()?;
    let body = &raw[end + 4..];
    (body.len() == length).then(|| (status, body.to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_trickling_peer_cannot_outlast_the_deadline() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let peer = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            // Each byte arrives well within the per-read timeout.
            for _ in 0..200 {
                if socket.write_all(b"x").is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let started = Instant::now();
        let mut stream = DeadlineStream {
            socket: TcpStream::connect(address).unwrap(),
            deadline: started + Duration::from_millis(200),
        };
        let mut received = Vec::new();
        assert!(stream.read_to_end(&mut received).is_err());
        assert!(started.elapsed() < Duration::from_secs(2));
        drop(stream);
        peer.join().unwrap();
    }
}
