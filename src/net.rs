//! Opening the encrypted WebSocket the V2 machines use, and checking which
//! TLS versions the machine accepts. Shared by the live connection and the
//! security check.
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, IpAddr, ServerName, UnixTime};
use rustls::{ClientConfig, SupportedProtocolVersion};
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::client::TlsStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::WebSocketStream;

pub const PORT: u16 = 28900;
pub type Ws = WebSocketStream<TlsStream<TcpStream>>;

/// The machines use self-signed certificates with no name on them, so there's
/// nothing to check against. The caller only ever dials the user's own network.
#[derive(Debug)]
struct SelfSigned(Arc<rustls::crypto::CryptoProvider>);

impl ServerCertVerifier for SelfSigned {
    fn verify_server_cert(
        &self, _: &CertificateDer, _: &[CertificateDer], _: &ServerName, _: &[u8], _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self, _: &[u8], _: &CertificateDer, _: &rustls::DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }
    fn verify_tls13_signature(
        &self, _: &[u8], _: &CertificateDer, _: &rustls::DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// A TLS config that accepts the machine's self-signed certificate. With
/// `only` set, it offers just that one protocol version, to test what the
/// machine accepts.
fn tls_config(only: Option<&'static SupportedProtocolVersion>) -> Result<ClientConfig, String> {
    // Deprecated only for lacking post-quantum algorithms, which these machines
    // don't use. It keeps the build free of extra C tools.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let builder = ClientConfig::builder_with_provider(provider.clone());
    let versioned = match only {
        Some(v) => builder.with_protocol_versions(&[v]),
        None => builder.with_safe_default_protocol_versions(),
    }
    .map_err(|e| e.to_string())?;
    Ok(versioned
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(SelfSigned(provider)))
        .with_no_client_auth())
}

async fn tcp(host: Ipv4Addr, wait: Duration, msg: &str) -> Result<TcpStream, String> {
    timeout(wait, TcpStream::connect((host, PORT)))
        .await
        .map_err(|_| msg.to_string())?
        .map_err(|e| format!("{msg} ({e})"))
}

pub async fn open_ws(host: Ipv4Addr, function: &str, id: &str) -> Result<Ws, String> {
    let wait = Duration::from_secs(12);
    let no_answer = "No answer. Check the address, and that the machine is on and up to date. Older firmware isn't supported";
    let stream = tcp(host, wait, no_answer).await?;
    let tls = tls_config(None)?;
    let server = ServerName::IpAddress(IpAddr::from(std::net::IpAddr::V4(host)));
    let stream = timeout(wait, tokio_rustls::TlsConnector::from(Arc::new(tls)).connect(server, stream))
        .await
        .map_err(|_| no_answer.to_string())?
        .map_err(|e| format!("Couldn't open a secure connection: {e}"))?;
    let mut request = format!("wss://{host}:{PORT}/websocket?id={id}&function={function}")
        .into_client_request()
        .map_err(|e| e.to_string())?;
    request.headers_mut().insert("Origin", "atomm://renderer".parse().unwrap());
    let (ws, _) = timeout(wait, tokio_tungstenite::client_async(request, stream))
        .await
        .map_err(|_| no_answer.to_string())?
        .map_err(|e| format!("Unexpected reply. Is this address an xTool machine? ({e})"))?;
    Ok(ws)
}

