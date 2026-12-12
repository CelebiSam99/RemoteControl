//! TLS 1.3 (rustls + ring). Her cihaz kendi kendine imzalı sertifika üretir.
//! Gerçek kimlik doğrulama parola + sertifika parmak izine bağlı HMAC ile yapılır
//! (bkz. security::auth_mac); bu yüzden istemci sertifikayı zincir olarak doğrulamaz
//! ama parmak izini kaydeder ve cihaz başına sabitleyebilir (TOFU).
use anyhow::{anyhow, Result};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, ServerConfig, SignatureScheme};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use tokio_rustls::{TlsAcceptor, TlsConnector};

pub const TLS_SNI: &str = "remotecontrol.local";

#[derive(Clone)]
pub struct Identity {
    pub cert_der: Vec<u8>,
    pub key_der: Vec<u8>,
}

impl Identity {
    pub fn generate(name: &str) -> Result<Identity> {
        let ck = rcgen::generate_simple_self_signed(vec![TLS_SNI.to_string(), name.to_string()])
            .map_err(|e| anyhow!("sertifika üretilemedi: {e}"))?;
        Ok(Identity { cert_der: ck.cert.der().to_vec(), key_der: ck.key_pair.serialize_der() })
    }

    pub fn fingerprint(&self) -> [u8; 32] {
        fingerprint(&self.cert_der)
    }
}

pub fn fingerprint(cert_der: &[u8]) -> [u8; 32] {
    Sha256::digest(cert_der).into()
}

pub fn fingerprint_hex(fp: &[u8; 32]) -> String {
    hex::encode(fp)
}

// Kapalı LAN için klasik TLS 1.3 (X25519 + AES-GCM/ChaCha20) yeterlidir; kuantum sonrası takas gerekmez.
#[allow(deprecated)]
fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

pub fn acceptor(id: &Identity) -> Result<TlsAcceptor> {
    let cfg = ServerConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(id.cert_der.clone())],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(id.key_der.clone())),
        )?;
    Ok(TlsAcceptor::from(Arc::new(cfg)))
}

#[derive(Debug)]
struct AcceptAny(Arc<CryptoProvider>);

impl ServerCertVerifier for AcceptAny {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

pub fn connector() -> Result<TlsConnector> {
    let p = provider();
    let cfg = ClientConfig::builder_with_provider(p.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AcceptAny(p)))
        .with_no_client_auth();
    Ok(TlsConnector::from(Arc::new(cfg)))
}

pub fn server_name() -> ServerName<'static> {
    ServerName::try_from(TLS_SNI).expect("geçerli ad")
}

/// El sıkışmadan sonra karşı tarafın sertifika parmak izi.
pub fn peer_fingerprint(conn: &rustls::CommonState) -> Result<[u8; 32]> {
    let certs = conn.peer_certificates().ok_or_else(|| anyhow!("sertifika yok"))?;
    let first = certs.first().ok_or_else(|| anyhow!("sertifika yok"))?;
    Ok(fingerprint(first.as_ref()))
}
