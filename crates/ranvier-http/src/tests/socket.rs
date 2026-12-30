//! Connections on which both sides say something.

use super::hostile::connected;
use super::*;
use futures_util::{SinkExt as _, StreamExt as _};
use tokio::io::{AsyncRead, AsyncWrite, DuplexStream};
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout};
use tokio_tungstenite::tungstenite::{Error, Message as Frame};
use tokio_tungstenite::{WebSocketStream, client_async};

const SECOND: Duration = Duration::from_secs(1);

type Client<I> = WebSocketStream<I>;

/// The client, or the status of the refusal.
async fn open<I>(io: I, path: &str, headers: &[(&str, &str)]) -> Result<(Client<I>, Response), u16>
where
    I: AsyncRead + AsyncWrite + Unpin,
{
    let mut request = http::Request::get(format!("ws://here{path}"))
        .header("host", "here")
        .header("connection", "keep-alive, Upgrade")
        .header("upgrade", "WebSocket")
        .header("sec-websocket-version", "13")
        .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    match client_async(request.body(()).unwrap(), io).await {
        Ok((client, answer)) => Ok((client, answer.map(|_| Body::empty()))),
        Err(Error::Http(answer)) => Err(answer.status().as_u16()),
        Err(error) => panic!("{error}"),
    }
}

/// The next that is said, or the end of the connection.
async fn hear<I: AsyncRead + AsyncWrite + Unpin>(client: &mut Client<I>) -> Option<Frame> {
    let next = timeout(10 * SECOND, client.next()).await;
    next.expect("something is said").and_then(Result::ok)
}

/// The code and the words of the farewell. After it the connection ends.
async fn farewell<I: AsyncRead + AsyncWrite + Unpin>(client: &mut Client<I>) -> (u16, String) {
    let said = hear(client).await;
    let Some(Frame::Close(Some(frame))) = said else {
        panic!("{said:?}");
    };
    assert_eq!(hear(client).await, None);
    (frame.code.into(), frame.reason.as_str().to_owned())
}

async fn echo(asked: WebSocket) -> Switched {
    asked.protocols(&["b", "a"]).run(async |mut socket| {
        if let Some(protocol) = socket.protocol() {
            let protocol = protocol.to_owned();
            socket.send(protocol).await.unwrap();
        }
        while let Some(message) = socket.receive().await {
            socket.send(message).await.unwrap();
        }
    })
}

#[tokio::test]
async fn htt_040_both_sides_say_something() {
    let endpoint = Endpoint::from(Routes::new().get("/", echo));
    let (mut client, answer) = open(connected(&endpoint), "/", &[]).await.unwrap();
    assert!(!answer.headers().contains_key("sec-websocket-protocol"));
    let long = "바다".repeat(100_000);
    let said = [
        Frame::text("hello"),
        Frame::text(""),
        Frame::binary(vec![0, 255]),
        Frame::text(long),
    ];
    for frame in said {
        client.send(frame.clone()).await.unwrap();
        assert_eq!(hear(&mut client).await, Some(frame));
    }
    client.send(Frame::Ping("there?".into())).await.unwrap();
    let pong = hear(&mut client).await;
    assert_eq!(pong, Some(Frame::Pong("there?".into())));

    // The server chooses.
    for (offered, chosen) in [("a", "a"), ("x, a,b", "b")] {
        let headers = [("sec-websocket-protocol", offered)];
        let (mut client, answer) = open(connected(&endpoint), "/", &headers).await.unwrap();
        assert_eq!(answer.headers()["sec-websocket-protocol"], chosen);
        assert_eq!(hear(&mut client).await, Some(Frame::text(chosen)));
    }
}

#[tokio::test]
async fn htt_040_what_asks_for_none() {
    let endpoint = Endpoint::from(Routes::new().get("/", echo));
    let all = [
        ("connection", "upgrade"),
        ("upgrade", "websocket"),
        ("sec-websocket-version", "13"),
        ("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ=="),
    ];
    let ask = async |headers: &[(&str, &str)]| {
        let mut request = http::Request::get("/");
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let answer = endpoint.ask(request.body(Body::empty()).unwrap()).await;
        let headers = ["connection", "upgrade", "sec-websocket-version"];
        let headers = headers.map(|name| answer.headers().get(name).cloned());
        let headers = headers.map(|it| it.map(|it| it.to_str().unwrap().to_owned()));
        (answer.status().as_u16(), headers)
    };
    assert_eq!(ask(&all).await.0, 101);
    let how = ["upgrade", "websocket", "13"].map(|it| Some(it.to_owned()));
    for missing in 0..all.len() {
        let mut some = all.to_vec();
        let (name, _) = some.remove(missing);
        assert_eq!(ask(&some).await, (426, how.clone()), "without {name}");
        some.push((name, "8"));
        let status = if name == "sec-websocket-key" {
            101
        } else {
            426
        };
        assert_eq!(ask(&some).await.0, status, "{name}: 8");
    }

    let contract = &Routes::<()>::new().get("/", echo).contracts()[0];
    let statuses = contract.answers.iter().filter_map(|it| it.status);
    let mut statuses: Vec<_> = statuses.map(|it| it.as_u16()).collect();
    statuses.sort_unstable();
    assert_eq!(statuses, [101, 403, 426]);
    let said = panics(|| Routes::<()>::new().post("/talk", echo));
    assert_eq!(said, "POST /talk takes a WebSocket, which begins with GET");
}

#[tokio::test]
async fn htt_041_the_page_of_another_site() {
    let elsewhere = "https://elsewhere.example.com";
    let app = "https://app.example.com";
    let alone = Endpoint::from(Routes::new().get("/", echo));
    let named = Routes::new().get("/", echo);
    let named = Endpoint::from(named.policy(OwnSite::only().and(app)));
    let inner = Routes::new()
        .nest("/all", Routes::new().get("/", echo).policy(AnySite))
        .nest(
            "/app",
            Routes::new()
                .get("/", echo)
                .policy(OwnSite::only().and(app)),
        )
        .get("/", echo)
        .recommended()
        .layer(tower_http::trace::TraceLayer::new_for_http())
        .layer(tower_http::compression::CompressionLayer::new());
    let inner = Endpoint::from(inner);
    let may = async |endpoint: &Endpoint, path: &str, headers: &[(&str, &str)]| match open(
        connected(endpoint),
        path,
        headers,
    )
    .await
    {
        Ok(_) => true,
        Err(status) => {
            assert_eq!(status, 403);
            false
        }
    };
    for endpoint in [&alone, &named, &inner] {
        assert!(may(endpoint, "/", &[]).await, "it is no browser");
        assert!(may(endpoint, "/", &[("origin", "https://here")]).await);
        let same = [("origin", elsewhere), ("sec-fetch-site", "same-origin")];
        assert!(may(endpoint, "/", &same).await);
        for other in [
            elsewhere,
            "https://here.example.com",
            "https://here:1",
            "null",
        ] {
            assert!(!may(endpoint, "/", &[("origin", other)]).await, "{other}");
        }
        let site = [("origin", "https://here"), ("sec-fetch-site", "cross-site")];
        assert!(!may(endpoint, "/", &site).await);
    }
    assert!(!may(&alone, "/", &[("origin", app)]).await);
    assert!(may(&named, "/", &[("origin", app)]).await);
    assert!(!may(&inner, "/", &[("origin", app)]).await);
    // The innermost counts.
    assert!(may(&inner, "/app", &[("origin", app)]).await);
    assert!(!may(&inner, "/app", &[("origin", elsewhere)]).await);
    assert!(may(&inner, "/all", &[("origin", elsewhere)]).await);
}

fn serve(routes: Routes<()>, finish_within: Duration) -> Running {
    let server = Server::bind(([127, 0, 0, 1], 0), routes).unwrap();
    let (address, stop) = (server.address(), Arc::new(Notify::new()));
    let stopped = stop.clone();
    let run = server.finish_within(finish_within);
    let run = run.run(async move { stopped.notified().await });
    Running {
        address,
        app: Arc::default(),
        stop,
        server: tokio::spawn(run),
    }
}

#[tokio::test]
async fn htt_042_the_server_stops() {
    let (tell, mut told) = mpsc::unbounded_channel();
    let talk = move |asked: WebSocket| {
        let tell = tell.clone();
        std::future::ready(asked.run(async move |mut socket| {
            assert_eq!(socket.receive().await, Some("hello".into()));
            assert_eq!(socket.receive().await, None);
            assert_eq!(socket.receive().await, None);
            socket.send("goodbye").await.unwrap();
            drop(socket);
            sleep(SECOND / 5).await;
            tell.send("written down").unwrap();
        }))
    };
    let running = serve(Routes::new().get("/", talk), MINUTE);
    let since = Instant::now();
    let stream = TcpStream::connect(running.address).await.unwrap();
    let (mut client, _) = open(stream, "/", &[]).await.unwrap();
    client.send(Frame::text("hello")).await.unwrap();
    // The stop comes after the message.
    client.send(Frame::Ping("".into())).await.unwrap();
    assert_eq!(hear(&mut client).await, Some(Frame::Pong("".into())));
    running.stop.notify_one();
    assert_eq!(hear(&mut client).await, Some(Frame::text("goodbye")));
    assert_eq!(farewell(&mut client).await, (1001, String::new()));
    let ended = timeout(10 * SECOND, running.server).await;
    ended.expect("nothing is left").unwrap().unwrap();
    assert_eq!(told.try_recv(), Ok("written down"), "the server waits");
    assert!(since.elapsed() < 2 * SECOND, "but not for more");
    drop(client);
}

#[tokio::test]
async fn htt_042_one_that_does_not_end() {
    let (tell, mut told) = mpsc::channel::<()>(1);
    let talk = move |asked: WebSocket| {
        let tell = tell.clone();
        std::future::ready(asked.run(async move |_socket| {
            let _tell = tell;
            std::future::pending().await
        }))
    };
    let running = serve(Routes::new().get("/", talk), SECOND / 5);
    let stream = TcpStream::connect(running.address).await.unwrap();
    let (mut client, _) = open(stream, "/", &[]).await.unwrap();
    running.stop.notify_one();
    let ended = timeout(10 * SECOND, running.server).await;
    ended.expect("it does not wait longer").unwrap().unwrap();
    assert_eq!(hear(&mut client).await, None, "it is cut off");
    let dropped = timeout(10 * SECOND, told.recv()).await;
    assert_eq!(dropped, Ok(None), "and so is what talks");
}

#[tokio::test]
async fn htt_037_an_open_one_is_a_connection() {
    let server = Server::bind(([127, 0, 0, 1], 0), Routes::new().get("/", echo)).unwrap();
    let address = server.address();
    tokio::spawn(server.connections(1).run(std::future::pending()));
    let connect = async || TcpStream::connect(address).await.unwrap();
    let (client, _) = open(connect().await, "/", &[]).await.unwrap();
    let next = tokio::spawn(ask(address, "GET /", "", ""));
    sleep(SECOND / 5).await;
    assert!(!next.is_finished(), "it waits");
    drop(client);
    let answer = timeout(10 * SECOND, next).await.unwrap().unwrap();
    assert!(answer.starts_with("HTTP/1.1 426 "), "{answer}");
}

#[tokio::test]
async fn htt_043_how_it_ends() {
    async fn talk(asked: WebSocket) -> Switched {
        asked.run(async |mut socket| match socket.receive().await {
            Some(Message::Text(text)) if text == "why" => socket.close(4001, &"가".repeat(50)),
            Some(Message::Text(text)) if text == "panic" => panic!("a secret"),
            Some(Message::Text(text)) if text == "1006" => socket.close(1006, ""),
            _ => {}
        })
    }
    let endpoint = Endpoint::from(Routes::new().get("/", talk).policy(BodyLimit(10)));
    let nothing = String::new;
    for (said, code, words) in [
        (Frame::text("0123456789"), 1000, nothing()),
        (Frame::text("why"), 4001, "가".repeat(41)),
        (Frame::text("panic"), 1011, nothing()),
        (Frame::text("1006"), 1011, nothing()),
        (Frame::text("0123456789a"), 1009, nothing()),
        (Frame::binary(vec![0; 60_000]), 1009, nothing()),
    ] {
        let (mut client, _) = open(connected(&endpoint), "/", &[]).await.unwrap();
        client.send(said.clone()).await.unwrap();
        assert_eq!(farewell(&mut client).await, (code, words), "{said:?}");
    }
    // What a proper client cannot say: words that are none, and a frame without a mask.
    for (bytes, code) in [
        (&[0x81, 0x81, 0, 0, 0, 0, 0xff][..], 1007),
        (&[0x81, 0x01, b'a'], 1002),
    ] {
        let (mut client, _) = open(connected(&endpoint), "/", &[]).await.unwrap();
        client.get_mut().write_all(bytes).await.unwrap();
        assert_eq!(farewell(&mut client).await, (code, nothing()));
    }
}

#[tokio::test]
async fn htt_043_the_client_goes() {
    let (tell, mut told) = mpsc::unbounded_channel();
    let talk = move |asked: WebSocket| {
        let tell = tell.clone();
        std::future::ready(asked.run(async move |mut socket| {
            socket.send("hello").await.unwrap();
            let heard = socket.receive().await;
            tell.send((heard, socket.send("still there?").await))
                .unwrap();
        }))
    };
    let endpoint = Endpoint::from(Routes::new().get("/", talk));
    let open = async || {
        let (mut client, _) = open(connected(&endpoint), "/", &[]).await.unwrap();
        assert_eq!(hear(&mut client).await, Some(Frame::text("hello")));
        client
    };
    let mut client: Client<DuplexStream> = open().await;
    client.close(None).await.unwrap();
    assert_eq!(told.recv().await, Some((None, Err(Gone))));
    let answer = hear(&mut client).await;
    assert!(matches!(answer, Some(Frame::Close(_))), "{answer:?}");
    assert_eq!(hear(&mut client).await, None);
    // Without a word.
    drop(open().await);
    assert_eq!(told.recv().await, Some((None, Err(Gone))));
}

#[tokio::test(start_paused = true)]
async fn htt_044_a_client_that_says_nothing() {
    let (tell, mut told) = mpsc::unbounded_channel();
    let talk = move |asked: WebSocket| {
        let tell = tell.clone();
        std::future::ready(asked.run(async move |mut socket| {
            let since = tokio::time::Instant::now();
            loop {
                // Whatever else happens meanwhile does not count.
                tokio::select! {
                    heard = socket.receive() => match heard {
                        Some(message) => tell.send((Some(message), since.elapsed())).unwrap(),
                        None => break,
                    },
                    () = sleep(SECOND) => {}
                }
            }
            tell.send((None, since.elapsed())).unwrap();
        }))
    };
    let endpoint = Endpoint::from(Routes::new().get("/", talk));
    // It is there, but takes nothing.
    let (_client, _) = open(connected(&endpoint), "/", &[]).await.unwrap();
    let (heard, after) = told.recv().await.unwrap();
    assert_eq!(heard, None);
    assert!((60..63).contains(&after.as_secs()), "{after:?}");

    // One that listens answers by itself.
    let (mut client, _) = open(connected(&endpoint), "/", &[]).await.unwrap();
    let since = tokio::time::Instant::now();
    let mut asked = 0;
    while since.elapsed() < 10 * MINUTE {
        if let Ok(Some(Ok(frame))) = timeout(SECOND, client.next()).await {
            assert_eq!(frame, Frame::Ping("".into()));
            asked += 1;
        }
    }
    assert!((15..=20).contains(&asked), "{asked}");
    client.send(Frame::text("hello")).await.unwrap();
    assert_eq!(told.recv().await.unwrap().0, Some("hello".into()));
}

#[tokio::test(start_paused = true)]
async fn htt_044_one_that_takes_nothing() {
    let (tell, mut told) = mpsc::unbounded_channel();
    let talk = move |asked: WebSocket| {
        let tell = tell.clone();
        std::future::ready(asked.run(async move |mut socket| {
            let since = tokio::time::Instant::now();
            while socket.send("x".repeat(60_000)).await.is_ok() {}
            tell.send(since.elapsed()).unwrap();
        }))
    };
    let endpoint = Endpoint::from(Routes::new().get("/", talk));
    let (_client, _) = open(connected(&endpoint), "/", &[]).await.unwrap();
    let after = told.recv().await.unwrap();
    assert!((30..32).contains(&after.as_secs()), "{after:?}");
}
