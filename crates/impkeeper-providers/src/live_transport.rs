use std::net::{TcpStream, ToSocketAddrs};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};

use crate::contract::MAX_RESPONSE_BYTES;
use crate::transport::{
    HttpRequest, HttpResponse, StreamedResponse, Transport, TransportError, exchange_http,
    exchange_http_cancellable, exchange_http_streaming, validate_request_target,
};

/// Upper bound of the 1-based provider request index accepted by the
/// documented `--inject-quota-at-request` fault injection.
pub const MAX_INJECTED_QUOTA_REQUEST: u32 = 64;

/// Exact synthetic HTTP 429 body returned by the documented live quota
/// injection (the accepted WP05 failover slices' documented quota error).
pub const INJECTED_QUOTA_BODY: &[u8] =
    br#"{"error":{"code":"insufficient_quota","message":"quota exhausted"}}"#;

/// Bounded, deterministic adapter-boundary quota injection state shared by
/// clones of one live transport. The transport counts provider HTTP requests
/// and replaces exactly the configured 1-based request with the documented
/// quota response without opening any network connection.
#[derive(Clone)]
pub struct QuotaInjection {
    request: u32,
    next: Arc<AtomicU32>,
    fired: Arc<AtomicBool>,
    noted: Arc<AtomicBool>,
}

impl QuotaInjection {
    /// Creates the injection for a 1-based provider request index in
    /// `1..=MAX_INJECTED_QUOTA_REQUEST`; out-of-range values yield `None`.
    pub fn new(request: u32) -> Option<Self> {
        (1..=MAX_INJECTED_QUOTA_REQUEST)
            .contains(&request)
            .then(|| Self {
                request,
                next: Arc::new(AtomicU32::new(0)),
                fired: Arc::new(AtomicBool::new(false)),
                noted: Arc::new(AtomicBool::new(false)),
            })
    }

    /// The configured 1-based provider request index of this invocation.
    pub fn request(&self) -> u32 {
        self.request
    }

    /// Resets the per-invocation counter, fired flag and one-shot note state.
    pub fn reset(&self) {
        self.next.store(0, Ordering::SeqCst);
        self.fired.store(false, Ordering::SeqCst);
        self.noted.store(false, Ordering::SeqCst);
    }

    /// Whether the configured request already received the injected response
    /// since the last reset.
    pub fn fired(&self) -> bool {
        self.fired.load(Ordering::SeqCst)
    }

    /// Returns `true` exactly once per firing since the last reset, so a caller
    /// prints one fault-injection note per invocation even when the invocation
    /// ends in an error after the injected response.
    pub fn take_note(&self) -> bool {
        self.fired.load(Ordering::SeqCst) && !self.noted.swap(true, Ordering::SeqCst)
    }

    fn matches_next_request(&self) -> bool {
        let index = self.next.fetch_add(1, Ordering::SeqCst).saturating_add(1);
        if index == self.request {
            self.fired.store(true, Ordering::SeqCst);
            true
        } else {
            false
        }
    }
}

/// HTTPS transport used by explicit live smoke and brokered loopback TLS. Accepts only
/// `https` requests, refuses malformed request targets before any socket is
/// opened, verifies the peer certificate and hostname with rustls against the
/// configured root store, follows no redirects and uses no proxy.
#[derive(Clone)]
pub struct LiveHttpsTransport {
    config: Arc<ClientConfig>,
    default_timeout_ms: u64,
    max_response_bytes: usize,
    quota_injection: Option<QuotaInjection>,
}

impl LiveHttpsTransport {
    /// Build the transport from the platform native root store; fails closed
    /// when no trust anchor can be loaded.
    pub fn from_native_roots(default_timeout_ms: u64) -> Result<Self, TransportError> {
        let loaded = rustls_native_certs::load_native_certs();
        Self::with_root_certificates(loaded.certs, default_timeout_ms, MAX_RESPONSE_BYTES)
    }

    /// Build the transport from an explicit PEM certificate-root file. Used by
    /// the operator provider route file for a private CA; fails closed on an
    /// unreadable, malformed or empty file.
    pub fn from_pem_file(
        path: &Path,
        default_timeout_ms: u64,
        max_response_bytes: usize,
    ) -> Result<Self, TransportError> {
        use rustls::pki_types::pem::PemObject;
        let certificates: Vec<CertificateDer<'static>> = CertificateDer::pem_file_iter(path)
            .map_err(|_| TransportError::Tls("unreadable root certificate file".into()))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| TransportError::Tls("malformed root certificate file".into()))?;
        Self::with_root_certificates(certificates, default_timeout_ms, max_response_bytes)
    }

    /// Build the transport from an explicit root set (loopback TLS fixtures
    /// and tests); fails closed when no valid trust anchor is present.
    pub fn with_root_certificates(
        certificates: Vec<CertificateDer<'static>>,
        default_timeout_ms: u64,
        max_response_bytes: usize,
    ) -> Result<Self, TransportError> {
        let mut roots = RootCertStore::empty();
        let (added, _ignored) = roots.add_parsable_certificates(certificates);
        if added == 0 {
            return Err(TransportError::Tls("no trusted root certificates".into()));
        }
        // The ring provider keeps the build dependency-light; the only
        // available provider feature in this workspace is ring.
        #[allow(deprecated)]
        let builder = ClientConfig::builder();
        let config = builder.with_root_certificates(roots).with_no_client_auth();
        Ok(Self {
            config: Arc::new(config),
            default_timeout_ms,
            max_response_bytes,
            quota_injection: None,
        })
    }

    /// Arms the bounded documented quota fault injection on this transport.
    pub fn with_quota_injection(mut self, injection: QuotaInjection) -> Self {
        self.quota_injection = Some(injection);
        self
    }

    /// The armed quota injection state (shared across clones), if any.
    pub fn quota_injection(&self) -> Option<QuotaInjection> {
        self.quota_injection.clone()
    }
}

impl Transport for LiveHttpsTransport {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        validate_request(request)?;
        if let Some(response) = self.injected_response(request) {
            return Ok(response);
        }
        let (tls, _, max_bytes) = self.connect(request)?;
        exchange_http(tls, request, max_bytes)
    }

    fn send_streaming(
        &self,
        request: &HttpRequest,
        on_chunk: &mut dyn FnMut(&[u8]) -> bool,
    ) -> Result<StreamedResponse, TransportError> {
        validate_request(request)?;
        if let Some(response) = self.injected_response(request) {
            return Ok(deliver_injected(response, on_chunk));
        }
        let (tls, _, max_bytes) = self.connect(request)?;
        exchange_http_streaming(tls, request, max_bytes, on_chunk)
    }

    fn send_cancellable(
        &self,
        request: &HttpRequest,
        on_chunk: &mut dyn FnMut(&[u8]) -> bool,
        cancel: &dyn Fn() -> bool,
    ) -> Result<StreamedResponse, TransportError> {
        validate_request(request)?;
        if let Some(response) = self.injected_response(request) {
            if cancel() {
                return Err(TransportError::Cancelled);
            }
            return Ok(deliver_injected(response, on_chunk));
        }
        let (tls, idle, max_bytes) = self.connect(request)?;
        let StreamOwned { conn, sock } = tls;
        exchange_http_cancellable(
            sock,
            |socket| StreamOwned::new(conn, socket),
            request,
            idle,
            max_bytes,
            on_chunk,
            cancel,
        )
    }
}

fn deliver_injected(
    response: HttpResponse,
    on_chunk: &mut dyn FnMut(&[u8]) -> bool,
) -> StreamedResponse {
    if response.body.is_empty() || on_chunk(&response.body) {
        StreamedResponse {
            response,
            aborted: false,
        }
    } else {
        StreamedResponse {
            response: HttpResponse {
                body: Vec::new(),
                ..response
            },
            aborted: true,
        }
    }
}

impl LiveHttpsTransport {
    fn injected_response(&self, _request: &HttpRequest) -> Option<HttpResponse> {
        let injection = self.quota_injection.as_ref()?;
        injection.matches_next_request().then(|| HttpResponse {
            status: 429,
            headers: vec![("Content-Type".to_string(), "application/json".to_string())],
            body: INJECTED_QUOTA_BODY.to_vec(),
            truncated: false,
        })
    }

    fn connect(
        &self,
        request: &HttpRequest,
    ) -> Result<(StreamOwned<ClientConnection, TcpStream>, Duration, usize), TransportError> {
        let server_name_text = request
            .host
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
            .unwrap_or(&request.host)
            .to_string();
        let server_name =
            ServerName::try_from(server_name_text).map_err(|_| TransportError::InvalidBaseUrl)?;
        let connection = ClientConnection::new(Arc::clone(&self.config), server_name)
            .map_err(|_| TransportError::Tls("TLS client setup failed".into()))?;
        let timeout_ms = if request.timeout_ms == 0 {
            self.default_timeout_ms
        } else {
            request.timeout_ms
        };
        let duration = Duration::from_millis(timeout_ms);
        let address = format!("{}:{}", request.host, request.port);
        let candidates = address
            .to_socket_addrs()
            .map_err(|err| TransportError::Io(err.to_string()))?;
        let mut stream = None;
        let mut last_error = None;
        for candidate in candidates {
            match TcpStream::connect_timeout(&candidate, duration) {
                Ok(connected) => {
                    stream = Some(connected);
                    break;
                }
                Err(err) => last_error = Some(err),
            }
        }
        let stream = match stream {
            Some(stream) => stream,
            None => {
                return Err(match last_error {
                    Some(err)
                        if matches!(
                            err.kind(),
                            std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                        ) =>
                    {
                        TransportError::Timeout
                    }
                    Some(err) => TransportError::Io(err.to_string()),
                    None => TransportError::Io("could not resolve host".into()),
                });
            }
        };
        stream
            .set_read_timeout(Some(duration))
            .map_err(|err| TransportError::Io(err.to_string()))?;
        stream
            .set_write_timeout(Some(duration))
            .map_err(|err| TransportError::Io(err.to_string()))?;

        let mut tls = StreamOwned::new(connection, stream);
        {
            let StreamOwned { conn, sock } = &mut tls;
            while conn.is_handshaking() {
                conn.complete_io(sock).map_err(map_handshake_error)?;
            }
        }
        let max_bytes = request.max_response_bytes.min(self.max_response_bytes);
        Ok((tls, duration, max_bytes))
    }
}

fn validate_request(request: &HttpRequest) -> Result<(), TransportError> {
    validate_request_target(request)?;
    if request.scheme != "https" {
        return Err(TransportError::InvalidBaseUrl);
    }
    Ok(())
}

fn map_handshake_error(err: std::io::Error) -> TransportError {
    match err.kind() {
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => TransportError::Timeout,
        _ => TransportError::Tls(format!("handshake failed: {err}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpListener};
    use std::thread::{self, JoinHandle};
    use std::time::Duration;

    use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
    use rustls::{ServerConfig, ServerConnection, StreamOwned as ServerStream};

    struct CertMaterial {
        cert_chain: Vec<CertificateDer<'static>>,
        key: PrivateKeyDer<'static>,
    }

    fn self_signed(names: &[&str]) -> CertMaterial {
        let certified = rcgen::generate_simple_self_signed(
            names
                .iter()
                .map(|name| name.to_string())
                .collect::<Vec<_>>(),
        )
        .expect("generate certificate");
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
            certified.signing_key.serialize_der(),
        ));
        CertMaterial {
            cert_chain: vec![certified.cert.der().clone()],
            key,
        }
    }

    enum Reply {
        Fixed(Vec<u8>),
        DelayThenFixed(Duration, Vec<u8>),
        /// Sends the bytes, then keeps the connection open for the duration.
        FixedThenStall(Vec<u8>, Duration),
        /// Sends the encrypted response a few wire bytes at a time.
        Trickle(Vec<u8>),
        /// Fails the server thread if any request byte arrives.
        ExpectNothing,
    }

    fn spawn_tls_server(cert: &CertMaterial, reply: Reply) -> (SocketAddr, JoinHandle<()>) {
        #[allow(deprecated)]
        let server_builder = ServerConfig::builder();
        let config = Arc::new(
            server_builder
                .with_no_client_auth()
                .with_single_cert(cert.cert_chain.clone(), cert.key.clone_key())
                .expect("server config"),
        );
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("local addr");
        let handle = thread::spawn(move || {
            let Ok((stream, _)) = listener.accept() else {
                return;
            };
            let connection = ServerConnection::new(config).expect("server connection");
            let mut tls = ServerStream::new(connection, stream);
            let request = read_request(&mut tls);
            let bytes = match reply {
                Reply::Fixed(bytes) => bytes,
                Reply::DelayThenFixed(delay, bytes) => {
                    thread::sleep(delay);
                    bytes
                }
                Reply::FixedThenStall(bytes, stall) => {
                    let _ = tls.write_all(&bytes);
                    let _ = tls.flush();
                    thread::sleep(stall);
                    return;
                }
                Reply::Trickle(bytes) => {
                    tls.conn.writer().write_all(&bytes).expect("buffer");
                    let mut wire = Vec::new();
                    while tls.conn.wants_write() {
                        tls.conn.write_tls(&mut wire).expect("encrypt");
                    }
                    for piece in wire.chunks(16) {
                        if tls.sock.write_all(piece).is_err() {
                            return;
                        }
                        thread::sleep(Duration::from_millis(30));
                    }
                    return;
                }
                Reply::ExpectNothing => {
                    assert!(request.map_or(true, |bytes| bytes.is_empty()));
                    return;
                }
            };
            let _ = tls.write_all(&bytes);
            let _ = tls.flush();
        });
        (addr, handle)
    }

    fn read_request<S: Read>(stream: &mut S) -> std::io::Result<Vec<u8>> {
        let mut buffer = Vec::new();
        let mut chunk = [0u8; 4096];
        let mut header_end = None;
        let mut content_length = 0usize;
        loop {
            let read = stream.read(&mut chunk)?;
            if read == 0 {
                break;
            }
            buffer.extend_from_slice(&chunk[..read]);
            if header_end.is_none()
                && let Some(position) = buffer.windows(4).position(|window| window == b"\r\n\r\n")
            {
                header_end = Some(position + 4);
                let head = String::from_utf8_lossy(&buffer[..position]);
                for line in head.split("\r\n") {
                    if let Some((name, value)) = line.split_once(':')
                        && name.eq_ignore_ascii_case("content-length")
                    {
                        content_length = value.trim().parse::<usize>().unwrap_or(0);
                    }
                }
            }
            if let Some(end) = header_end
                && buffer.len() >= end + content_length
            {
                break;
            }
        }
        Ok(buffer)
    }

    fn https_transport(cert: &CertMaterial, timeout_ms: u64) -> LiveHttpsTransport {
        LiveHttpsTransport::with_root_certificates(
            cert.cert_chain.clone(),
            timeout_ms,
            MAX_RESPONSE_BYTES,
        )
        .expect("transport")
    }

    fn https_request(addr: SocketAddr, path: &str, body: &[u8]) -> HttpRequest {
        let mut request = HttpRequest::post("localhost", addr.port(), path, body.to_vec());
        request.scheme = "https".into();
        request
    }

    const OK_RESPONSE: &[u8] =
        b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\n\r\n{\"ok\":true}";

    #[test]
    fn a_stalled_https_response_is_cancelled_before_its_timeout() {
        let cert = self_signed(&["localhost"]);
        let (addr, handle) = spawn_tls_server(
            &cert,
            Reply::DelayThenFixed(Duration::from_secs(2), Vec::new()),
        );
        let transport = https_transport(&cert, 20_000);
        let started = std::time::Instant::now();
        let result = transport.send_cancellable(
            &https_request(addr, "/v1/chat/completions", b"{}"),
            &mut |_| true,
            &|| started.elapsed() > Duration::from_millis(300),
        );
        assert_eq!(result, Err(TransportError::Cancelled));
        assert!(started.elapsed() < Duration::from_millis(1_500));
        handle.join().expect("server");
    }

    #[test]
    fn a_cancellation_during_https_connect_sends_no_request() {
        let cert = self_signed(&["localhost"]);
        let (addr, handle) = spawn_tls_server(&cert, Reply::ExpectNothing);
        let result = https_transport(&cert, 5_000).send_cancellable(
            &https_request(addr, "/v1/chat/completions", b"{}"),
            &mut |_| true,
            &|| true,
        );
        assert_eq!(result, Err(TransportError::Cancelled));
        handle.join().expect("server");
    }

    #[test]
    fn a_stalled_https_body_is_cancelled_mid_response() {
        let cert = self_signed(&["localhost"]);
        let head = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n".to_vec();
        let (addr, handle) =
            spawn_tls_server(&cert, Reply::FixedThenStall(head, Duration::from_secs(2)));
        let received = std::cell::Cell::new(false);
        let started = std::time::Instant::now();
        let result = https_transport(&cert, 20_000).send_cancellable(
            &https_request(addr, "/v1/chat/completions", b"{}"),
            &mut |_| {
                received.set(true);
                true
            },
            &|| received.get(),
        );
        assert_eq!(result, Err(TransportError::Cancelled));
        assert!(received.get());
        assert!(started.elapsed() < Duration::from_millis(1_500));
        handle.join().expect("server");
    }

    #[test]
    fn a_trickled_tls_record_neither_times_out_nor_delays_a_cancel() {
        let cert = self_signed(&["localhost"]);
        // The record takes longer than the idle timeout, each piece does not.
        let (addr, handle) = spawn_tls_server(&cert, Reply::Trickle(OK_RESPONSE.to_vec()));
        let response = https_transport(&cert, 200)
            .send_cancellable(
                &https_request(addr, "/v1/chat/completions", b"{}"),
                &mut |_| true,
                &|| false,
            )
            .expect("response");
        assert_eq!(response.response.status, 200);
        handle.join().expect("server");

        let mut long = OK_RESPONSE.to_vec();
        long.resize(4_000, b' ');
        let (addr, handle) = spawn_tls_server(&cert, Reply::Trickle(long));
        let started = std::time::Instant::now();
        let result = https_transport(&cert, 20_000).send_cancellable(
            &https_request(addr, "/v1/chat/completions", b"{}"),
            &mut |_| true,
            &|| started.elapsed() > Duration::from_millis(300),
        );
        assert_eq!(result, Err(TransportError::Cancelled));
        assert!(started.elapsed() < Duration::from_millis(1_500));
        handle.join().expect("server");
    }

    #[test]
    fn a_slow_https_response_survives_the_poll_slices() {
        let cert = self_signed(&["localhost"]);
        let (addr, handle) = spawn_tls_server(
            &cert,
            Reply::DelayThenFixed(Duration::from_millis(450), OK_RESPONSE.to_vec()),
        );
        let response = https_transport(&cert, 5_000)
            .send_cancellable(
                &https_request(addr, "/v1/chat/completions", b"{}"),
                &mut |_| true,
                &|| false,
            )
            .expect("response");
        assert_eq!(response.response.status, 200);
        handle.join().expect("server");
    }

    #[test]
    fn live_https_roundtrip_and_chunked_response() {
        let cert = self_signed(&["localhost"]);
        let (addr, handle) = spawn_tls_server(&cert, Reply::Fixed(OK_RESPONSE.to_vec()));
        let transport = https_transport(&cert, 2_000);
        let response = transport
            .send(&https_request(
                addr,
                "/v1/chat/completions",
                b"{\"prompt\":\"ok\"}",
            ))
            .expect("https roundtrip");
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"{\"ok\":true}".to_vec());
        assert_eq!(response.header("content-type"), Some("application/json"));
        handle.join().expect("server joined");

        let chunked = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n".to_vec();
        let (addr, handle) = spawn_tls_server(&cert, Reply::Fixed(chunked));
        let response = transport
            .send(&https_request(addr, "/v1/messages", b"{}"))
            .expect("chunked roundtrip");
        assert_eq!(response.body, b"hello world".to_vec());
        handle.join().expect("server joined");
    }

    #[test]
    fn live_https_streaming_delivers_chunks_and_stops_on_abort() {
        let cert = self_signed(&["localhost"]);
        let chunk1 = b"data: one\n\n";
        let chunk2 = b"data: two\n\n";
        let mut chunked = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
        chunked.extend_from_slice(format!("{:x}\r\n", chunk1.len()).as_bytes());
        chunked.extend_from_slice(chunk1);
        chunked.extend_from_slice(b"\r\n");
        chunked.extend_from_slice(format!("{:x}\r\n", chunk2.len()).as_bytes());
        chunked.extend_from_slice(chunk2);
        chunked.extend_from_slice(b"\r\n0\r\n\r\n");
        let (addr, handle) = spawn_tls_server(&cert, Reply::Fixed(chunked));
        let transport = https_transport(&cert, 2_000);
        let mut delivered: Vec<Vec<u8>> = Vec::new();
        let mut calls = 0usize;
        let streamed = transport
            .send_streaming(&https_request(addr, "/v1/messages", b"{}"), &mut |chunk| {
                calls += 1;
                if delivered.len() == 1 {
                    return false;
                }
                delivered.push(chunk.to_vec());
                true
            })
            .expect("streamed");
        assert!(streamed.aborted);
        assert_eq!(calls, 2);
        assert_eq!(streamed.response.status, 200);
        assert_eq!(delivered, vec![chunk1.to_vec()]);
        assert_eq!(streamed.response.body, chunk1.to_vec());
        handle.join().expect("server joined");
    }

    #[test]
    fn live_https_rejects_untrusted_certificate_and_plaintext_peer() {
        let server_cert = self_signed(&["localhost"]);
        let other_cert = self_signed(&["localhost"]);
        let (addr, handle) = spawn_tls_server(&server_cert, Reply::Fixed(OK_RESPONSE.to_vec()));
        let transport = https_transport(&other_cert, 2_000);
        let error = transport
            .send(&https_request(addr, "/v1/chat/completions", b"{}"))
            .expect_err("untrusted certificate must fail");
        assert!(matches!(error, TransportError::Tls(_)), "got {error:?}");
        drop(handle);

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let handle = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\n\r\nplaintext");
            }
        });
        let transport = https_transport(&server_cert, 2_000);
        let error = transport
            .send(&https_request(addr, "/v1/chat/completions", b"{}"))
            .expect_err("plaintext peer must fail");
        assert!(matches!(error, TransportError::Tls(_)), "got {error:?}");
        drop(handle);
    }

    #[test]
    fn live_https_enforces_response_bound_and_timeout() {
        let cert = self_signed(&["localhost"]);
        let large = b"HTTP/1.1 200 OK\r\nContent-Length: 4096\r\n\r\n".to_vec();
        let (addr, handle) = spawn_tls_server(&cert, Reply::Fixed(large));
        let transport =
            LiveHttpsTransport::with_root_certificates(cert.cert_chain.clone(), 2_000, 128)
                .expect("transport");
        let error = transport
            .send(&https_request(addr, "/v1/chat/completions", b"{}"))
            .expect_err("oversized response must fail");
        assert_eq!(error, TransportError::ResponseTooLarge);
        drop(handle);

        let overflow_chunk =
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n1\r\nA\r\nffffffffffffffff\r\n"
                .to_vec();
        let (addr, handle) = spawn_tls_server(&cert, Reply::Fixed(overflow_chunk));
        let error = transport
            .send(&https_request(addr, "/v1/chat/completions", b"{}"))
            .expect_err("overflowing chunk size must fail");
        assert_eq!(error, TransportError::ResponseTooLarge);
        drop(handle);

        let (addr, handle) = spawn_tls_server(
            &cert,
            Reply::DelayThenFixed(Duration::from_millis(600), OK_RESPONSE.to_vec()),
        );
        let transport = https_transport(&cert, 150);
        let error = transport
            .send(&https_request(addr, "/v1/chat/completions", b"{}"))
            .expect_err("slow response must time out");
        assert_eq!(error, TransportError::Timeout);
        drop(handle);
    }

    #[test]
    fn live_https_refuses_non_https_and_injection_targets() {
        let cert = self_signed(&["localhost"]);
        let transport = https_transport(&cert, 1_000);
        let mut http = HttpRequest::post("localhost", 80, "/", b"{}".to_vec());
        http.scheme = "http".into();
        assert_eq!(transport.send(&http), Err(TransportError::InvalidBaseUrl));

        let mut bad_host = https_request("127.0.0.1:1".parse::<SocketAddr>().unwrap(), "/", b"{}");
        bad_host.host = "evil.test\r\nX-Injected: 1".into();
        assert_eq!(
            transport.send(&bad_host),
            Err(TransportError::InvalidBaseUrl)
        );

        let mut bad_userinfo =
            https_request("127.0.0.1:1".parse::<SocketAddr>().unwrap(), "/", b"{}");
        bad_userinfo.host = "user@evil.test".into();
        assert_eq!(
            transport.send(&bad_userinfo),
            Err(TransportError::InvalidBaseUrl)
        );

        let mut bad_path = https_request("127.0.0.1:1".parse::<SocketAddr>().unwrap(), "/", b"{}");
        bad_path.path = "/ok\r\nX-Injected: 1".into();
        assert_eq!(
            transport.send(&bad_path),
            Err(TransportError::InvalidBaseUrl)
        );

        let mut bad_header_name =
            https_request("127.0.0.1:1".parse::<SocketAddr>().unwrap(), "/", b"{}");
        bad_header_name.headers = vec![("Bad Name".into(), "value".into())];
        assert_eq!(
            transport.send(&bad_header_name),
            Err(TransportError::InvalidBaseUrl)
        );

        let mut bad_header_value =
            https_request("127.0.0.1:1".parse::<SocketAddr>().unwrap(), "/", b"{}");
        bad_header_value.headers = vec![("X-Test".into(), "a\r\nb".into())];
        assert_eq!(
            transport.send(&bad_header_value),
            Err(TransportError::InvalidBaseUrl)
        );
    }

    #[test]
    fn live_https_rejects_hostname_mismatch_with_trusted_certificate() {
        let wrong_name = self_signed(&["wrong.test"]);
        let (addr, handle) = spawn_tls_server(&wrong_name, Reply::Fixed(OK_RESPONSE.to_vec()));
        let transport = https_transport(&wrong_name, 2_000);
        let error = transport
            .send(&https_request(addr, "/v1/chat/completions", b"{}"))
            .expect_err("hostname mismatch must fail");
        assert!(matches!(error, TransportError::Tls(_)), "got {error:?}");
        drop(handle);
    }

    #[test]
    fn live_https_construction_fails_closed_without_roots() {
        assert!(matches!(
            LiveHttpsTransport::with_root_certificates(Vec::new(), 1_000, 128),
            Err(TransportError::Tls(_))
        ));
        let invalid = CertificateDer::from(vec![0u8, 1, 2, 3]);
        assert!(matches!(
            LiveHttpsTransport::with_root_certificates(vec![invalid], 1_000, 128),
            Err(TransportError::Tls(_))
        ));
    }

    #[test]
    fn quota_injection_bounds_and_reset() {
        assert!(QuotaInjection::new(0).is_none());
        assert!(QuotaInjection::new(65).is_none());
        assert_eq!(QuotaInjection::new(1).expect("min").request(), 1);
        assert_eq!(QuotaInjection::new(64).expect("max").request(), 64);
        let cert = self_signed(&["localhost"]);
        let injection = QuotaInjection::new(1).expect("injection");
        let transport = https_transport(&cert, 200).with_quota_injection(injection.clone());
        let request = https_request("127.0.0.1:1".parse().unwrap(), "/", b"{}");
        assert!(transport.quota_injection().is_some());
        assert_eq!(transport.send(&request).expect("injected").status, 429);
        assert!(injection.fired());
        injection.reset();
        assert!(!injection.fired());
        assert_eq!(transport.send(&request).expect("injected").status, 429);
        assert!(injection.fired());
    }

    #[test]
    fn injected_quota_returns_documented_response_without_network() {
        let cert = self_signed(&["localhost"]);
        let injection = QuotaInjection::new(1).expect("injection");
        let transport = https_transport(&cert, 200).with_quota_injection(injection.clone());
        // Port 1 on loopback refuses connections: a response proves no socket
        // or TLS handshake was attempted for the injected request.
        let request = https_request(
            "127.0.0.1:1".parse::<SocketAddr>().unwrap(),
            "/v1/chat/completions",
            b"{}",
        );
        let response = transport.send(&request).expect("injected response");
        assert_eq!(response.status, 429);
        assert_eq!(response.header("content-type"), Some("application/json"));
        assert_eq!(response.body, INJECTED_QUOTA_BODY.to_vec());
        assert_eq!(
            response.body,
            br#"{"error":{"code":"insufficient_quota","message":"quota exhausted"}}"#.to_vec()
        );
        assert!(injection.fired());

        injection.reset();
        let mut chunks = Vec::new();
        let streamed = transport
            .send_streaming(&request, &mut |chunk| {
                chunks.push(chunk.to_vec());
                true
            })
            .expect("injected streaming response");
        assert!(!streamed.aborted);
        assert_eq!(streamed.response.status, 429);
        assert_eq!(streamed.response.body, INJECTED_QUOTA_BODY.to_vec());
        assert_eq!(chunks, vec![INJECTED_QUOTA_BODY.to_vec()]);
        assert!(injection.fired());
    }

    #[test]
    fn injected_quota_replaces_only_the_configured_request() {
        let cert = self_signed(&["localhost"]);
        let (addr, handle) = spawn_tls_server(&cert, Reply::Fixed(OK_RESPONSE.to_vec()));
        let injection = QuotaInjection::new(2).expect("injection");
        let transport = https_transport(&cert, 2_000).with_quota_injection(injection.clone());
        let request = https_request(addr, "/v1/chat/completions", b"{}");
        let first = transport
            .send_streaming(&request, &mut |_| true)
            .expect("first request reaches provider");
        assert_eq!(first.response.status, 200);
        assert!(!injection.fired());
        let second = transport
            .send_streaming(&request, &mut |_| true)
            .expect("second request is injected");
        assert_eq!(second.response.status, 429);
        assert_eq!(second.response.body, INJECTED_QUOTA_BODY.to_vec());
        assert!(injection.fired());
        handle.join().expect("server joined");
    }

    #[test]
    fn injected_quota_note_is_emitted_once_per_firing_and_rearmed_by_reset() {
        let injection = QuotaInjection::new(1).expect("injection");
        assert!(!injection.take_note());
        assert!(injection.matches_next_request());
        assert!(injection.take_note());
        assert!(!injection.take_note());
        injection.reset();
        assert!(!injection.take_note());
        assert!(injection.matches_next_request());
        assert!(injection.take_note());
        assert!(!injection.take_note());
    }
}
