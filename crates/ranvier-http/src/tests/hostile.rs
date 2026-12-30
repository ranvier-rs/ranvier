//! Clients that keep what they do not use.

use super::*;
use crate::patient::Patient;
use crate::server::Connection;
use std::sync::atomic::AtomicBool;
use tokio::io::DuplexStream;
use tokio::time::{sleep, timeout};

const SOON: Duration = Duration::from_millis(100);

/// It takes requests as long as the test runs.
fn run(server: Server) -> SocketAddr {
    let address = server.address();
    tokio::spawn(server.run(std::future::pending()));
    address
}

fn bind(routes: Routes<()>) -> Server {
    Server::bind(([127, 0, 0, 1], 0), routes).unwrap()
}

/// A connection in memory: what one side does the other sees before any time goes by.
pub(super) fn connected(endpoint: &Endpoint) -> DuplexStream {
    let (client, server) = tokio::io::duplex(1 << 16);
    let peer = Arc::new(Peer {
        address: [127, 0, 0, 1].into(),
        proxies: Proxies::default(),
        stopping: Stopping::default(),
    });
    let endpoint = endpoint.clone();
    let connection = Connection { peer, endpoint };
    tokio::spawn(connection.answer(Patient::new(server, None)));
    client
}

struct Flag(Arc<AtomicBool>);
impl Drop for Flag {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

#[tokio::test(start_paused = true)]
async fn htt_036_an_answer_that_nobody_takes() {
    let is_over = Arc::new(AtomicBool::new(false));
    let over = is_over.clone();
    let news = move || {
        let over = Flag(over.clone());
        std::future::ready(Sse::new(async move |events| {
            let _over = over;
            loop {
                events.send(Event::new("x".repeat(60_000))).await;
            }
        }))
    };
    let large = async || "x".repeat(50 << 20);
    let routes = Endpoint::from(Routes::new().get("/news", news).get("/large", large));
    for path in ["/news", "/large"] {
        let mut stream = connected(&routes);
        let get = format!("GET {path} HTTP/1.1\r\nhost: here\r\n\r\n");
        stream.write_all(get.as_bytes()).await.unwrap();
        sleep(MINUTE).await;
        let mut all = Vec::new();
        // What was under way comes still.
        let read = timeout(SOON, stream.read_to_end(&mut all)).await;
        _ = read.expect("the connection has ended");
        assert!(all.len() < 50 << 20, "{path}");
    }
    assert!(is_over.load(Ordering::SeqCst));
}

#[tokio::test(start_paused = true)]
async fn htt_036_an_answer_that_is_taken_slowly() {
    let large = async || "x".repeat(1 << 20);
    let mut stream = connected(&Routes::new().get("/", large).into());
    let get = b"GET / HTTP/1.1\r\nhost: here\r\nconnection: close\r\n\r\n";
    stream.write_all(get).await.unwrap();
    let (mut length, mut part) = (0, vec![0; 1 << 20]);
    let since = tokio::time::Instant::now();
    loop {
        let read = stream.read(&mut part).await.unwrap();
        if read == 0 {
            break;
        }
        length += read;
        sleep(MINUTE / 6).await;
    }
    assert!(length > 1 << 20);
    assert!(since.elapsed() > MINUTE);
}

#[tokio::test]
async fn htt_037_more_connections_than_there_may_be() {
    let address = run(bind(Routes::new().get("/", hello)).connections(2));
    let first = TcpStream::connect(address).await.unwrap();
    let _second = TcpStream::connect(address).await.unwrap();
    sleep(SOON).await;
    let third = tokio::spawn(ask(address, "GET /", "", ""));
    sleep(3 * SOON).await;
    assert!(!third.is_finished(), "it waits");
    drop(first);
    let answer = timeout(MINUTE / 6, third).await.unwrap().unwrap();
    assert!(answer.starts_with("HTTP/1.1 200 "), "{answer}");
}

#[cfg(feature = "http2")]
mod http2 {
    use super::*;
    use hyper::client::conn::http2::{SendRequest, handshake};
    use hyper_util::rt::{TokioExecutor, TokioIo};
    use tokio::sync::Mutex;

    type Client = SendRequest<http_body_util::Empty<bytes::Bytes>>;

    async fn connect(routes: &Endpoint) -> (Client, JoinHandle<hyper::Result<()>>) {
        let stream = TokioIo::new(connected(routes));
        let (client, connection) = handshake(TokioExecutor::new(), stream).await.unwrap();
        (client, tokio::spawn(connection))
    }

    async fn get(client: &mut Client, path: &str) -> http::Response<hyper::body::Incoming> {
        let request = http::Request::get(format!("http://here{path}"));
        let request = request.body(http_body_util::Empty::new()).unwrap();
        client.send_request(request).await.unwrap()
    }

    #[tokio::test(start_paused = true)]
    async fn htt_008_one_that_asks_for_nothing() {
        let (tell, told) = tokio::sync::mpsc::channel::<&str>(1);
        let told = Arc::new(Mutex::new(told));
        let news = move || {
            let told = told.clone();
            std::future::ready(Sse::new(async move |events| {
                while let Some(news) = told.lock().await.recv().await {
                    events.send(Event::new(news)).await;
                }
            }))
        };
        let late = async || {
            sleep(2 * MINUTE).await;
            "late"
        };
        let routes = Routes::new().get("/", hello).get("/late", late);
        let routes = Endpoint::from(routes.get("/news", news));

        // It answers every ping.
        let (mut idle, ended) = connect(&routes).await;
        get(&mut idle, "/").await;
        let (mut waits, _on) = connect(&routes).await;
        let (mut listens, _listening) = connect(&routes).await;
        let mut heard = get(&mut listens, "/news").await.into_body();
        let since = tokio::time::Instant::now();
        let mut other = waits.clone();
        let late = tokio::spawn(async move { get(&mut waits, "/late").await.status() });
        _ = timeout(3 * MINUTE, ended).await.expect("it is closed");
        assert!(since.elapsed() > MINUTE / 3, "{:?}", since.elapsed());
        assert!(since.elapsed() < MINUTE, "{:?}", since.elapsed());
        // A request that is under way is one, however long it takes.
        assert_eq!(get(&mut other, "/").await.status(), 200);
        assert_eq!(late.await.unwrap(), 200);
        // Its time begins again with the answer.
        sleep(MINUTE / 6).await;
        assert_eq!(get(&mut other, "/").await.status(), 200);

        // Whoever listens hears everything to the end.
        tell.send("news").await.unwrap();
        drop(tell);
        let mut text = String::new();
        while let Some(frame) = http_body_util::BodyExt::frame(&mut heard).await {
            text += std::str::from_utf8(&frame.unwrap().into_data().unwrap()).unwrap();
        }
        let news = text.trim_start_matches(":\n\n");
        assert_eq!(news, "data: \"news\"\n\n");
    }
}
