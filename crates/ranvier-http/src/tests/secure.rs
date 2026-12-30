//! Over TLS.

use super::*;
use std::path::PathBuf;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_rustls::rustls::pki_types::{CertificateDer, ServerName};
use tokio_rustls::rustls::{ClientConfig, RootCertStore, crypto::aws_lc_rs};

struct Folder(PathBuf);
impl Folder {
    fn new(name: &str) -> Self {
        let name = format!("ranvier-http-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&folder).unwrap();
        Self(folder)
    }

    fn write(&self, name: &str, text: &str) -> PathBuf {
        let file = self.0.join(name);
        std::fs::write(&file, text).unwrap();
        file
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        _ = std::fs::remove_dir_all(&self.0);
    }
}

type Own = rcgen::CertifiedKey<rcgen::KeyPair>;

fn own() -> Own {
    rcgen::generate_simple_self_signed(["localhost".to_owned()]).unwrap()
}

async fn connect(
    address: SocketAddr,
    trusted: &CertificateDer<'static>,
    protocols: &[&str],
) -> std::io::Result<TlsStream<TcpStream>> {
    let mut roots = RootCertStore::empty();
    roots.add(trusted.clone()).unwrap();
    let provider = Arc::new(aws_lc_rs::default_provider());
    let config = ClientConfig::builder_with_provider(provider);
    let config = config.with_safe_default_protocol_versions().unwrap();
    let mut config = config.with_root_certificates(roots).with_no_client_auth();
    config.alpn_protocols = protocols.iter().map(|it| it.as_bytes().to_vec()).collect();
    let stream = TcpStream::connect(address).await?;
    let name = ServerName::try_from("localhost").unwrap();
    TlsConnector::from(Arc::new(config))
        .connect(name, stream)
        .await
}

#[tokio::test]
async fn htt_031_a_certificate_that_is_renewed() {
    let folder = Folder::new("renewed");
    let (old, new) = (own(), own());
    let certificate = folder.write("cert.pem", &old.cert.pem());
    let key = folder.write("key.pem", &old.signing_key.serialize_pem());
    let tls = Tls::files(&certificate, &key).unwrap();
    let server = Server::bind(([127, 0, 0, 1], 0), Routes::new().get("/", hello)).unwrap();
    let server = server.tls(tls);
    let address = server.address();
    let stop = Arc::new(Notify::new());
    let stopped = stop.clone();
    let running = tokio::spawn(server.run(async move { stopped.notified().await }));

    let mut stream = connect(address, old.cert.der(), &[]).await.unwrap();
    let get = b"GET / HTTP/1.1\r\nhost: here\r\nconnection: close\r\n\r\n";
    stream.write_all(get).await.unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).await.unwrap();
    assert!(answer.ends_with("\"hello\""), "{answer}");
    let plain = ask(address, "GET /", "", "").await;
    assert!(!plain.contains("hello"), "{plain}");

    let after_a_minute = async || {
        tokio::time::pause();
        tokio::time::sleep(Duration::from_secs(61)).await;
        tokio::time::resume();
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    folder.write("cert.pem", &new.cert.pem());
    after_a_minute().await;
    connect(address, old.cert.der(), &[])
        .await
        .expect("the key is not there yet");
    folder.write("key.pem", &new.signing_key.serialize_pem());
    after_a_minute().await;
    connect(address, new.cert.der(), &[]).await.unwrap();
    assert!(connect(address, old.cert.der(), &[]).await.is_err());

    stop.notify_one();
    running.await.unwrap().unwrap();
}

#[test]
fn htt_031_files_that_are_none() {
    let folder = Folder::new("wrong");
    let (one, other) = (own(), own());
    let certificate = folder.write("cert.pem", &one.cert.pem());
    let key = folder.write("key.pem", &other.signing_key.serialize_pem());
    let empty = folder.write("empty.pem", "");
    let missing = folder.0.join("missing.pem");
    for (certificate, key, named) in [
        (&certificate, &key, "cert.pem"),
        (&certificate, &empty, "empty.pem"),
        (&certificate, &missing, "missing.pem"),
        (&missing, &key, "missing.pem"),
        (&empty, &key, "empty.pem"),
    ] {
        let error = Tls::files(certificate, key).unwrap_err().to_string();
        assert!(error.contains(named), "{error}");
    }
}

#[cfg(feature = "http2")]
#[tokio::test]
async fn htt_032_http_2() {
    use http_body_util::{BodyExt, Empty};
    use hyper::client::conn::http2;
    use hyper_util::rt::{TokioExecutor, TokioIo};

    async fn who(ClientIp(address): ClientIp, uri: http::Uri) -> String {
        format!("{address} {}", uri.path())
    }
    async fn talk<I>(io: I, scheme: &str)
    where
        I: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    {
        let shaken = http2::handshake(TokioExecutor::new(), TokioIo::new(io)).await;
        let (mut client, connection) = shaken.unwrap();
        tokio::spawn(connection);
        let ask = |method: &str, origin: &str| {
            let request = http::Request::builder().method(method);
            let request = request.uri(format!("{scheme}://example.com/who"));
            let request = request.header("origin", origin);
            request.body(Empty::<bytes::Bytes>::new()).unwrap()
        };
        let answer = client.send_request(ask("GET", "https://other.com"));
        let answer = answer.await.unwrap();
        assert_eq!(answer.version(), http::Version::HTTP_2);
        let body = answer.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(body, "127.0.0.1 /who");
        // There is no header `host`, and still it is known which site this is.
        for (origin, status) in [("https://example.com", 200), ("https://other.com", 403)] {
            let answer = client.send_request(ask("POST", origin)).await.unwrap();
            assert_eq!(answer.status(), status, "{origin}");
        }
    }

    let folder = Folder::new("http2");
    let own = own();
    let certificate = folder.write("cert.pem", &own.cert.pem());
    let key = folder.write("key.pem", &own.signing_key.serialize_pem());
    let routes = Routes::<()>::new().any("/who", who);
    let endpoint = Endpoint::from(routes.policy(OwnSite::only()));
    for is_secure in [true, false] {
        let server = Server::bind(([127, 0, 0, 1], 0), endpoint.clone()).unwrap();
        let server = match is_secure {
            true => server.tls(Tls::files(&certificate, &key).unwrap()),
            false => server,
        };
        let address = server.address();
        let stop = Arc::new(Notify::new());
        let stopped = stop.clone();
        let running = tokio::spawn(server.run(async move { stopped.notified().await }));
        if is_secure {
            let protocols = ["h2", "http/1.1"];
            let stream = connect(address, own.cert.der(), &protocols).await.unwrap();
            assert_eq!(stream.get_ref().1.alpn_protocol(), Some(&b"h2"[..]));
            talk(stream, "https").await;
        } else {
            talk(TcpStream::connect(address).await.unwrap(), "http").await;
        }
        stop.notify_one();
        running.await.unwrap().unwrap();
    }
}

/// Reads until the server ends the connection, while nothing else happens.
async fn ends_after(mut stream: TcpStream) -> Duration {
    tokio::time::sleep(Duration::from_millis(100)).await;
    tokio::time::pause();
    let since = tokio::time::Instant::now();
    _ = stream.read_to_end(&mut Vec::new()).await;
    let elapsed = since.elapsed();
    tokio::time::resume();
    elapsed
}

#[tokio::test]
async fn htt_008_a_client_that_says_nothing_over_tls() {
    let folder = Folder::new("silent");
    let own = own();
    let certificate = folder.write("cert.pem", &own.cert.pem());
    let key = folder.write("key.pem", &own.signing_key.serialize_pem());
    let server = Server::bind(([127, 0, 0, 1], 0), Routes::new()).unwrap();
    let server = server.tls(Tls::files(certificate, key).unwrap());
    let address = server.address();
    tokio::spawn(server.run(std::future::pending()));
    let mut stream = TcpStream::connect(address).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    tokio::time::pause();
    tokio::time::sleep(Duration::from_secs(31)).await;
    // The news of the end may take a moment, in which a clock that stands still
    // would go on to the next thing the server has to do.
    tokio::time::resume();
    let mut rest = Vec::new();
    let end = tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut rest));
    _ = end.await.expect("the server ends it");
}

#[cfg(feature = "http2")]
#[tokio::test]
async fn htt_032_a_client_that_is_gone_without_a_word() {
    let server = Server::bind(([127, 0, 0, 1], 0), Routes::new()).unwrap();
    let address = server.address();
    tokio::spawn(server.run(std::future::pending()));
    let mut stream = TcpStream::connect(address).await.unwrap();
    // How HTTP/2 begins, and an empty frame of settings.
    let begin = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n\0\0\0\x04\0\0\0\0\0";
    stream.write_all(begin).await.unwrap();
    let elapsed = ends_after(stream).await;
    assert!(elapsed > Duration::from_secs(20), "{elapsed:?}");
    assert!(elapsed < Duration::from_secs(90), "{elapsed:?}");
}
