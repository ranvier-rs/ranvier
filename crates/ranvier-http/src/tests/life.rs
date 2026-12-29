//! How a server lives, and how it ends.

use super::*;
use std::sync::atomic::AtomicBool;
use tokio::sync::{mpsc, oneshot};
use tokio::time::sleep;

const SECOND: Duration = Duration::from_secs(1);

struct Lives {
    address: SocketAddr,
    stop: oneshot::Sender<()>,
    server: JoinHandle<std::io::Result<()>>,
}

fn run(server: Server) -> Lives {
    let address = server.address();
    let (stop, stopped) = oneshot::channel();
    let server = tokio::spawn(server.run(async { _ = stopped.await }));
    Lives {
        address,
        stop,
        server,
    }
}

fn bind(routes: Routes<()>) -> Server {
    Server::bind(([127, 0, 0, 1], 0), routes).unwrap()
}

#[tokio::test]
async fn htt_026_a_notice_before_the_end() {
    let health = Health::new().check("fine", async || Ok(()));
    let routes = Routes::new().get("/hello", hello);
    let server = bind(routes.nest("/", health.routes()));
    assert_eq!(server.longest_stop(), 30 * SECOND);
    let server = server.health(&health).finish_within(SECOND);
    assert_eq!(server.longest_stop(), 6 * SECOND);
    let server = server.notice(Duration::from_millis(500));
    assert_eq!(server.longest_stop(), Duration::from_millis(1500));

    let Lives {
        address,
        stop,
        server,
    } = run(server);
    let ready = ask(address, "GET /readyz", "", "").await;
    assert!(ready.starts_with("HTTP/1.1 200 "), "{ready}");
    let since = Instant::now();
    stop.send(()).unwrap();
    sleep(Duration::from_millis(50)).await;
    let ready = ask(address, "GET /readyz", "", "").await;
    assert!(ready.starts_with("HTTP/1.1 503 "), "{ready}");
    assert!(ready.ends_with(r#"{"ready":false,"stopping":true,"checks":{}}"#));
    let live = ask(address, "GET /livez", "", "").await;
    assert!(live.starts_with("HTTP/1.1 200 "), "{live}");
    let hello = ask(address, "GET /hello", "", "").await;
    assert!(hello.starts_with("HTTP/1.1 200 "), "{hello}");
    server.await.unwrap().unwrap();
    assert!(since.elapsed() >= Duration::from_millis(500));
    assert!(TcpStream::connect(address).await.is_err());

    let lives = run(bind(Routes::new()).notice(MINUTE));
    lives.stop.send(()).unwrap();
    let ended = tokio::time::timeout(10 * SECOND, lives.server).await;
    ended.expect("nobody can see it").unwrap().unwrap();
}

#[tokio::test(start_paused = true)]
async fn htt_027_what_is_checked() {
    let is_there = Arc::new(AtomicBool::new(true));
    let looks = Arc::new(AtomicU32::new(0));
    let (there, looked) = (is_there.clone(), looks.clone());
    let health = Health::new()
        .check("fine", async || Ok(()))
        .check("store", move || {
            looked.fetch_add(1, Ordering::SeqCst);
            let is_there = there.load(Ordering::SeqCst);
            async move { is_there.then_some(()).ok_or("a secret".into()) }
        });
    let endpoint = Endpoint::from(health.routes::<()>());
    let ready = async || {
        let mut answer = answer(&endpoint, "GET", "/readyz").await;
        assert_eq!(answer.headers()["cache-control"], "no-store");
        let body = answer.body_mut().read(1000).await.unwrap();
        (
            answer.status().as_u16(),
            String::from_utf8(body.to_vec()).unwrap(),
        )
    };
    let fine = r#"{"ready":true,"checks":{"fine":true,"store":true}}"#;
    for _ in 0..3 {
        assert_eq!(ready().await, (200, fine.to_owned()));
    }
    assert_eq!(looks.load(Ordering::SeqCst), 1);
    is_there.store(false, Ordering::SeqCst);
    sleep(SECOND).await;
    let not = r#"{"ready":false,"checks":{"fine":true,"store":false}}"#;
    assert_eq!(ready().await, (503, not.to_owned()));
    is_there.store(true, Ordering::SeqCst);
    sleep(SECOND).await;
    assert_eq!(ready().await.0, 200);
    assert_eq!(answer(&endpoint, "GET", "/livez").await.status(), 200);

    // They are done at the same time, and none for longer than two seconds.
    let slow = async || {
        sleep(MINUTE).await;
        Ok(())
    };
    let breaks = async || panic!("not in the answer");
    let health = Health::new()
        .check("a", slow)
        .check("b", slow)
        .check("c", breaks);
    let endpoint = Endpoint::from(health.routes::<()>());
    let since = tokio::time::Instant::now();
    let said = text(&endpoint, "GET", "/readyz").await;
    assert_eq!(
        said,
        r#"{"ready":false,"checks":{"a":false,"b":false,"c":false}}"#
    );
    assert_eq!(since.elapsed(), 2 * SECOND);

    let twice = || Health::new().check("a", slow).check("a", slow);
    assert!(panics(twice).contains("two checks are named"));
    assert!(
        health
            .routes::<()>()
            .contracts()
            .iter()
            .all(|it| it.internal)
    );
}

#[derive(Serialize, JsonSchema)]
struct News {
    text: &'static str,
}

/// Counts those that are not dropped.
struct Counted(Arc<AtomicU32>);
impl Counted {
    fn new(count: &Arc<AtomicU32>) -> Self {
        count.fetch_add(1, Ordering::SeqCst);
        Self(count.clone())
    }
}
impl Drop for Counted {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

#[tokio::test(start_paused = true)]
async fn htt_028_events() {
    let (sent, tellers) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0)));
    let (sends, teller) = (sent.clone(), Counted::new(&tellers));
    let events = Sse::new(async move |events| {
        let _teller = teller;
        let one = Event::new(News { text: "a\nb" }).name("news").id("7");
        events.send(one).await;
        sends.fetch_add(1, Ordering::SeqCst);
        sleep(Duration::from_secs(40)).await;
        for _ in 0..4 {
            events.send(Event::new(News { text: "c" })).await;
            sends.fetch_add(1, Ordering::SeqCst);
        }
    });
    let mut response = events.into_response();
    assert_eq!(response.headers()["content-type"], "text/event-stream");
    assert_eq!(response.headers()["cache-control"], "no-cache");
    assert_eq!(response.headers()["x-accel-buffering"], "no");
    let next = async |response: &mut Response| {
        let frame = http_body_util::BodyExt::frame(response.body_mut()).await?;
        let data = frame.unwrap().into_data().unwrap();
        Some(String::from_utf8(data.to_vec()).unwrap())
    };
    assert_eq!(sent.load(Ordering::SeqCst), 0, "nobody has listened yet");
    let first = "event: news\nid: 7\ndata: {\"text\":\"a\\nb\"}\n\n";
    assert_eq!(next(&mut response).await.unwrap(), first);
    let since = tokio::time::Instant::now();
    assert_eq!(next(&mut response).await.unwrap(), ":\n\n");
    assert_eq!(since.elapsed(), 15 * SECOND);
    assert_eq!(next(&mut response).await.unwrap(), ":\n\n");
    let other = "data: {\"text\":\"c\"}\n\n";
    assert_eq!(next(&mut response).await.unwrap(), other);
    assert_eq!(since.elapsed(), 40 * SECOND);
    sleep(SECOND).await;
    assert!(sent.load(Ordering::SeqCst) <= 3, "nobody has taken more");
    for _ in 0..3 {
        assert_eq!(next(&mut response).await.unwrap(), other);
    }
    assert_eq!(next(&mut response).await, None);
    assert_eq!(tellers.load(Ordering::SeqCst), 0);

    for wrong in ["a\nb", "a\rb"] {
        assert!(panics(|| Event::new(1).id(wrong)).contains("does not fit"));
        assert!(panics(|| Event::new(1).name(wrong)).contains("does not fit"));
    }
}

#[tokio::test]
async fn htt_028_a_client_that_goes_away() {
    let tellers = Arc::new(AtomicU32::new(0));
    let count = tellers.clone();
    let news = move || {
        let teller = Counted::new(&count);
        std::future::ready(Sse::new(async move |events| {
            let _teller = teller;
            events.send(Event::new(1)).await;
            std::future::pending().await
        }))
    };
    let lives = run(bind(Routes::new().get("/", news)));
    let mut stream = TcpStream::connect(lives.address).await.unwrap();
    let get = b"GET / HTTP/1.1\r\nhost: here\r\n\r\n";
    stream.write_all(get).await.unwrap();
    let mut heard = Vec::new();
    while !heard.ends_with(b"data: 1\n\n\r\n") {
        assert_ne!(stream.read_buf(&mut heard).await.unwrap(), 0);
    }
    assert_eq!(tellers.load(Ordering::SeqCst), 1);
    drop(stream);
    let since = Instant::now();
    while tellers.load(Ordering::SeqCst) > 0 {
        assert!(since.elapsed() < 10 * SECOND);
        sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn htt_029_what_has_no_end() {
    let (begun, mut begins) = mpsc::unbounded_channel();
    let is_done = Arc::new(AtomicBool::new(false));
    let (tell, done) = (begun.clone(), is_done.clone());
    let news = move |stopping: Stopping| {
        _ = tell.send(());
        let news = Sse::new(async |events| {
            events.send(Event::new("news")).await;
            std::future::pending().await
        });
        std::future::ready(news.until(stopping))
    };
    let tell = begun.clone();
    let waits = move |stopping: Stopping| {
        _ = tell.send(());
        async move {
            assert!(!stopping.has_begun());
            stopping.begins().await;
            assert!(stopping.has_begun());
            Problem::new(503, "ask somebody else")
        }
    };
    let tell = begun.clone();
    let words = move || {
        _ = tell.send(());
        std::future::ready(Sse::new(async |events| {
            sleep(Duration::from_millis(300)).await;
            events.send(Event::new("the last word")).await;
        }))
    };
    let task = move |stopping: Stopping| {
        let (tell, done) = (begun.clone(), done.clone());
        tokio::spawn(async move {
            _ = tell.send(());
            stopping.begins().await;
            sleep(Duration::from_millis(400)).await;
            done.store(true, Ordering::SeqCst);
            drop(stopping);
        });
        std::future::ready(NoContent)
    };
    let routes = Routes::new()
        .get("/news", news)
        .get("/waits", waits)
        .get("/words", words)
        .get("/task", task);
    let lives = run(bind(routes).finish_within(MINUTE));
    let mut answers = Vec::new();
    for path in ["news", "waits", "words", "task"] {
        let get = format!("GET /{path}");
        let address = lives.address;
        answers.push(tokio::spawn(
            async move { ask(address, &get, "", "").await },
        ));
        begins.recv().await.unwrap();
    }
    sleep(Duration::from_millis(50)).await;
    let since = Instant::now();
    lives.stop.send(()).unwrap();
    lives.server.await.unwrap().unwrap();
    assert!(since.elapsed() < 10 * SECOND);
    assert!(is_done.load(Ordering::SeqCst), "it was waited for");
    let ends = [
        "data: \"news\"\n\n\r\n0\r\n\r\n",
        "\"detail\":\"ask somebody else\"}",
        "data: \"the last word\"\n\n\r\n0\r\n\r\n",
        "\r\n\r\n",
    ];
    for (answer, end) in answers.into_iter().zip(ends) {
        let answer = answer.await.unwrap();
        assert!(answer.ends_with(end), "{answer}");
    }
    let nobody = Stopping::default();
    assert!(!nobody.has_begun());
    let begins = tokio::time::timeout(Duration::from_millis(20), nobody.begins());
    assert!(begins.await.is_err());
}

#[tokio::test(start_paused = true)]
async fn htt_030_a_limit_for_the_time() {
    let dropped = Arc::new(AtomicU32::new(0));
    let count = dropped.clone();
    let long = move || {
        let counted = Counted::new(&count);
        async move {
            let _counted = counted;
            sleep(MINUTE).await;
            "too late"
        }
    };
    let news = async || {
        Sse::new(async |events| {
            sleep(MINUTE).await;
            events.send(Event::new(1)).await;
        })
    };
    let routes = Routes::<()>::new()
        .get("/long", long)
        .get("/news", news)
        .policy(TimeLimit(3 * SECOND));
    let contracts = routes.contracts();
    let statuses = contracts[0].answers.iter().filter_map(|it| it.status);
    assert!(statuses.map(|it| it.as_u16()).any(|it| it == 503));
    let endpoint = Endpoint::from(routes);
    let since = tokio::time::Instant::now();
    let refused = answer(&endpoint, "GET", "/long").await;
    assert_eq!(refused.status(), 503);
    assert_eq!(since.elapsed(), 3 * SECOND);
    assert_eq!(dropped.load(Ordering::SeqCst), 0);
    let news = text(&endpoint, "GET", "/news").await;
    assert!(news.ends_with("data: 1\n\n"), "{news}");
}

#[tokio::test]
async fn htt_008_a_request_that_does_not_come() {
    for begun in ["", "P", "GET / HT"] {
        let lives = run(bind(Routes::new()));
        let mut stream = TcpStream::connect(lives.address).await.unwrap();
        stream.write_all(begun.as_bytes()).await.unwrap();
        sleep(Duration::from_millis(100)).await;
        tokio::time::pause();
        let since = tokio::time::Instant::now();
        let mut answer = Vec::new();
        _ = stream.read_to_end(&mut answer).await;
        assert!(since.elapsed() < 40 * SECOND, "{begun:?}");
        tokio::time::resume();
    }
}

#[tokio::test(start_paused = true)]
async fn htt_026_one_that_asks_while_it_is_told_to_stop() {
    let health = Health::new().check("slow", async || {
        sleep(SECOND).await;
        Ok(())
    });
    let endpoint = Endpoint::from(health.routes::<()>());
    let asked = tokio::spawn(async move { answer(&endpoint, "GET", "/readyz").await });
    sleep(SECOND / 2).await;
    health.leave();
    assert_eq!(asked.await.unwrap().status(), 503);
}
