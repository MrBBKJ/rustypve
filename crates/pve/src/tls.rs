//! TLS z przypiętym certyfikatem. Przejęte z Mugs (MIT lub Apache-2.0, pliki LICENSE-*).

use std::io::{Read as _, Write as _};
use std::sync::Arc;

use rustls::client::Resumption;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{self, WebPkiSupportedAlgorithms};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, OtherError, SignatureScheme, StreamOwned};
use sha2::{Digest as _, Sha256};
use ureq::unversioned::transport::{
    Buffers, ConnectionDetails, Connector, LazyBuffers, NextTimeout, Transport, TransportAdapter,
};

use crate::{Error, Fingerprint};

/// Certyfikat inny niż przypięty. Odcisk jedzie w samym błędzie, więc dotyczy tylko tego
/// jednego połączenia.
#[derive(Debug)]
pub(crate) struct Mismatch(pub Fingerprint);

impl std::fmt::Display for Mismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("certificate not pinned")
    }
}

impl std::error::Error for Mismatch {}

/// Przyjmuje tylko przypięty certyfikat (`None`: żaden). Przypięcie zastępuje sprawdzanie
/// nazwy, łańcucha i dat, nigdy dowód, że serwer ma klucz.
#[derive(Debug)]
struct Pin {
    expect: Option<Fingerprint>,
    algorithms: WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for Pin {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let seen = Fingerprint(Sha256::digest(end_entity).into());
        if self.expect == Some(seen) {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::Other(OtherError(Arc::new(Mismatch(seen)))))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        crypto::verify_tls12_signature(message, cert, dss, &self.algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        crypto::verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

/// Łącznik rustls z ureq nie przyjmuje własnego weryfikatora: ten jest taki sam, z naszym.
#[derive(Debug)]
pub(crate) struct PinnedTls {
    config: Arc<ClientConfig>,
    name: ServerName<'static>,
}

impl PinnedTls {
    pub fn new(host: &str, expect: Option<Fingerprint>) -> Result<PinnedTls, Error> {
        #[expect(
            deprecated,
            reason = "ring nie ma kluczy postkwantowych; drugi dostawca wymaga kompilatora C"
        )]
        let provider = Arc::new(crypto::ring::default_provider());
        let pin = Arc::new(Pin {
            expect,
            algorithms: provider.signature_verification_algorithms,
        });
        let mut config = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|_| Error::Unreachable(i18n::tr!("błąd TLS", "TLS error")))?
            .dangerous()
            .with_custom_certificate_verifier(pin)
            .with_no_client_auth();
        // Wznowiona sesja omija weryfikator.
        config.resumption = Resumption::disabled();
        let name = ServerName::try_from(host.to_string()).map_err(|_| Error::BadAddress)?;
        Ok(PinnedTls {
            config: Arc::new(config),
            name,
        })
    }
}

impl PinnedTls {
    /// Konfiguracja i nazwa dla połączenia poza ureq (websocket konsoli).
    pub(crate) fn parts(&self) -> (Arc<ClientConfig>, ServerName<'static>) {
        (Arc::clone(&self.config), self.name.clone())
    }
}

impl<In: Transport> Connector<In> for PinnedTls {
    type Out = PinnedStream;

    fn connect(
        &self,
        details: &ConnectionDetails,
        chained: Option<In>,
    ) -> Result<Option<PinnedStream>, ureq::Error> {
        let Some(tcp) = chained else {
            return Ok(None);
        };
        let mut conn = ClientConnection::new(Arc::clone(&self.config), self.name.clone())?;
        let mut sock = TransportAdapter::new(tcp.boxed(), Arc::clone(&details.current_time));
        sock.set_timeout(details.timeout);
        if let Err(error) = conn.complete_io(&mut sock) {
            return Err(match mismatch(&error) {
                Some(seen) => ureq::Error::Other(Box::new(Mismatch(seen))),
                None => error.into(),
            });
        }
        Ok(Some(PinnedStream {
            buffers: LazyBuffers::new(
                details.config.input_buffer_size(),
                details.config.output_buffer_size(),
            ),
            stream: StreamOwned::new(conn, sock),
        }))
    }
}

/// Odcisk zobaczonego certyfikatu, gdy błąd uzgadniania to niezgodność z przypiętym.
/// Dla websocketu konsoli (`crates/console`).
pub fn certificate_mismatch(error: &std::io::Error) -> Option<Fingerprint> {
    mismatch(error)
}

fn mismatch(error: &std::io::Error) -> Option<Fingerprint> {
    match error.get_ref()?.downcast_ref::<rustls::Error>()? {
        rustls::Error::Other(OtherError(inner)) => inner.downcast_ref::<Mismatch>().map(|m| m.0),
        _ => None,
    }
}

pub(crate) struct PinnedStream {
    buffers: LazyBuffers,
    stream: StreamOwned<ClientConnection, TransportAdapter>,
}

impl std::fmt::Debug for PinnedStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PinnedStream")
    }
}

impl Transport for PinnedStream {
    fn buffers(&mut self) -> &mut dyn Buffers {
        &mut self.buffers
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), ureq::Error> {
        self.stream.get_mut().set_timeout(timeout);
        self.stream.write_all(&self.buffers.output()[..amount])?;
        Ok(())
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, ureq::Error> {
        self.stream.get_mut().set_timeout(timeout);
        let amount = self.stream.read(self.buffers.input_append_buf())?;
        self.buffers.input_appended(amount);
        Ok(amount > 0)
    }

    fn is_open(&mut self) -> bool {
        self.stream.get_mut().get_mut().is_open()
    }

    fn is_tls(&self) -> bool {
        true
    }
}
