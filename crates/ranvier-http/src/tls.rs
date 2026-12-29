use std::fmt;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::crypto::aws_lc_rs;
use tokio_rustls::rustls::pki_types::pem::PemObject;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tokio_rustls::rustls::{ServerConfig, version};

/// How often the files are read again.
const AGAIN: Duration = Duration::from_secs(60);

/// The certificate of a server, and its key.
#[derive(Clone)]
pub struct Tls(Arc<Files>);

struct Files {
    certificate: PathBuf,
    key: PathBuf,
    now: RwLock<(Vec<u8>, TlsAcceptor)>,
}

impl Tls {
    /// From two files in PEM: the certificate with those that lead to its authority, and
    /// its key.
    ///
    /// They are read again every minute, so that a renewed certificate is used without a
    /// restart. Until both fit together, the server goes on with the last ones that did.
    ///
    /// # Errors
    ///
    /// If one of them cannot be read, or they do not belong together.
    pub fn files(certificate: impl Into<PathBuf>, key: impl Into<PathBuf>) -> io::Result<Self> {
        let (certificate, key) = (certificate.into(), key.into());
        let now = RwLock::new(read(&certificate, &key)?);
        Ok(Self(Arc::new(Files {
            certificate,
            key,
            now,
        })))
    }

    pub(crate) fn acceptor(&self) -> TlsAcceptor {
        let now = self.0.now.read().unwrap_or_else(PoisonError::into_inner);
        now.1.clone()
    }

    pub(crate) async fn watch(self) {
        loop {
            tokio::time::sleep(AGAIN).await;
            let files = self.0.clone();
            // The disk may be somewhere else.
            _ = tokio::task::spawn_blocking(move || files.look()).await;
        }
    }
}

impl Files {
    fn look(&self) {
        match read(&self.certificate, &self.key) {
            Ok(new) => {
                let mut now = self.now.write().unwrap_or_else(PoisonError::into_inner);
                // Clients that come back can go on where they were with the old one.
                if new.0 != now.0 {
                    tracing::info!("the certificate was renewed");
                    *now = new;
                }
            }
            Err(error) => tracing::warn!(%error, "the certificate cannot be read again"),
        }
    }
}

fn read(certificate: &PathBuf, key: &PathBuf) -> io::Result<(Vec<u8>, TlsAcceptor)> {
    let of = |file: &PathBuf, error: &dyn fmt::Display| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{}: {error}", file.display()),
        )
    };
    let chain = std::fs::read(certificate).map_err(|error| of(certificate, &error))?;
    let secret = std::fs::read(key).map_err(|error| of(key, &error))?;
    let certificates = CertificateDer::pem_slice_iter(&chain)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| of(certificate, &error))?;
    let secret = PrivateKeyDer::from_pem_slice(&secret).map_err(|error| of(key, &error))?;
    let provider = Arc::new(aws_lc_rs::default_provider());
    let versions = [&version::TLS13, &version::TLS12];
    let config = ServerConfig::builder_with_provider(provider).with_protocol_versions(&versions);
    let mut config = config
        .and_then(|config| {
            let config = config.with_no_client_auth();
            config.with_single_cert(certificates, secret)
        })
        .map_err(|error| of(certificate, &error))?;
    #[cfg(feature = "http2")]
    config.alpn_protocols.push(b"h2".to_vec());
    config.alpn_protocols.push(b"http/1.1".to_vec());
    Ok((chain, TlsAcceptor::from(Arc::new(config))))
}

/// Without the key.
impl fmt::Debug for Tls {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Tls").field(&self.0.certificate).finish()
    }
}
