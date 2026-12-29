use super::*;
use crate::{
    Cx, End, Failure, Flow, Flows, Items, Local, MemoryStore, Outcome, Signal, StreamWorkflow,
    Workflow,
};
use ranvier_http::{Event, Health, Json, Routes, Sse, State};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep};

const fn millis(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

type Log = Arc<Mutex<Vec<&'static str>>>;

fn say(log: &Log, what: &'static str) {
    log.lock().unwrap().push(what);
}

struct Api {
    local: Local<MemoryStore, Log>,
    log: Log,
}

async fn work(cx: Cx<Log>, millis: u64) -> Result<u64, Failure> {
    say(&cx, "begins");
    sleep(Duration::from_millis(millis)).await;
    say(&cx, "worked");
    Ok(millis)
}

fn long() -> Workflow<Log, u64, u64> {
    Flow::new("long").step("work", work).build()
}

const ANSWER: Signal<u64> = Signal::new("answer");

async fn take(_: Cx<Log>, (_, answer): (u64, Option<crate::Answer<u64>>)) -> Result<u64, Failure> {
    Ok(answer.map_or(0, |answer| answer.value))
}

fn asks() -> Workflow<Log, u64, u64> {
    let days = Duration::from_secs(3 * 24 * 60 * 60);
    let flow = Flow::new("asks").wait_for(&ANSWER, days);
    flow.step("take", take).build()
}

async fn count(_: Cx<Log>, to: u64, items: Items<u64>) -> Result<u64, Failure> {
    for item in 1..=to {
        sleep(millis(50)).await;
        items.send(item).await?;
    }
    Ok(to)
}

fn counts() -> StreamWorkflow<Log, u64, u64, u64> {
    Flow::new("counts").stream("count", count).build()
}

async fn wait_for_long(State(api): State<Api>) -> Json<u64> {
    let outcome = api.local.run(&long(), "long", &300).await.unwrap();
    say(&api.log, "answered");
    match outcome {
        Outcome::Ended(End::Completed(millis)) => Json(millis),
        other => panic!("{other:?}"),
    }
}

async fn wait_for_days(State(api): State<Api>) -> Json<bool> {
    let outcome = api.local.run(&asks(), "asks", &1).await;
    Json(outcome.is_ok())
}

async fn stream(State(api): State<Api>) -> Sse<u64> {
    let mut running = api.local.open(&counts(), "counts", &6).await.unwrap();
    Sse::new(async move |events| {
        while let Some(item) = running.next().await {
            events.send(Event::new(item)).await;
        }
        let outcome = running.outcome().await.unwrap();
        let Outcome::Ended(End::Completed(count)) = outcome else {
            return;
        };
        events.send(Event::new(count).name("end")).await;
    })
}

struct Lives {
    client: Client<MemoryStore>,
    log: Log,
    front: SocketAddr,
    last: SocketAddr,
    stop: oneshot::Sender<()>,
    ended: JoinHandle<Result<(), ServiceError>>,
}

impl Lives {
    fn new(finish_within: Duration) -> Self {
        let (client, log) = (Client::new(MemoryStore::new()), Log::default());
        let flows = Flows::new().with(long()).with(asks()).with_stream(counts());
        let runner = Runner::new(&client, log.clone(), flows);
        let health = Health::new()
            .check("store", client.clone())
            .check("runner", runner.handle());
        let api = Api {
            local: runner.local(),
            log: log.clone(),
        };
        let routes = Routes::new()
            .get("/long", wait_for_long)
            .get("/days", wait_for_days)
            .get("/stream", stream);
        let anywhere = ([127, 0, 0, 1], 0);
        let front = Server::bind(anywhere, routes.with_state(Arc::new(api))).unwrap();
        let front = front.health(&health).notice(millis(100));
        let front = front.finish_within(finish_within);
        let last = Server::bind(anywhere, health.routes::<()>()).unwrap();
        let addresses = (front.address(), last.address());
        let service = Service::new().runner(runner).last(last).server(front);
        let (stop, stopped) = oneshot::channel();
        let ended = tokio::spawn(service.run(async { _ = stopped.await }));
        Self {
            client,
            log,
            front: addresses.0,
            last: addresses.1,
            stop,
            ended,
        }
    }

    async fn begins(&self) {
        while self.log.lock().unwrap().is_empty() {
            sleep(millis(5)).await;
        }
    }
}

async fn ask(address: SocketAddr, path: &str) -> std::io::Result<String> {
    let mut stream = TcpStream::connect(address).await?;
    let get = format!("GET {path} HTTP/1.1\r\nhost: here\r\nconnection: close\r\n\r\n");
    stream.write_all(get.as_bytes()).await?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer).await?;
    Ok(answer)
}

fn asking(address: SocketAddr, path: &'static str) -> JoinHandle<std::io::Result<String>> {
    tokio::spawn(ask(address, path))
}

#[tokio::test]
async fn svc_001_the_order_of_the_end() {
    let lives = Lives::new(Duration::from_secs(30));
    let answer = asking(lives.front, "/long");
    lives.begins().await;
    // One that nobody waits for: the runner is not done with it when the server is.
    lives.client.start(&long(), "other", &700).await.unwrap();
    sleep(millis(50)).await;
    lives.stop.send(()).unwrap();
    sleep(millis(20)).await;
    let ready = ask(lives.last, "/readyz").await.unwrap();
    assert!(ready.starts_with("HTTP/1.1 503"), "{ready}");
    assert!(ready.contains("\"stopping\":true"));
    ask(lives.front, "/none")
        .await
        .expect("the notice is not over");

    let answer = answer.await.unwrap().unwrap();
    assert!(answer.ends_with("\r\n\r\n300"), "{answer}");
    sleep(millis(50)).await;
    // Its address is free. To be refused there can take seconds.
    drop(std::net::TcpListener::bind(lives.front).expect("the server has ended"));
    ask(lives.last, "/livez")
        .await
        .expect("the runner still works");
    lives.ended.await.unwrap().unwrap();
    assert!(ask(lives.last, "/livez").await.is_err());
    let said = lives.log.lock().unwrap().clone();
    assert_eq!(said, ["begins", "begins", "worked", "answered", "worked"]);
}

#[tokio::test]
async fn svc_002_one_that_fails() {
    let said = Log::default();
    let part = |service: Service, stage, name: &'static str, fails: bool| {
        let log = said.clone();
        service.part(stage, Duration::ZERO, async move |stop| {
            if fails {
                return Err(ServiceError::Runner(StoreError::Unavailable));
            }
            stop.await;
            sleep(millis(20)).await;
            say(&log, name);
            Ok(())
        })
    };
    let service = part(Service::new(), Stage::Last, "last", false);
    let service = part(service, Stage::Runners, "runner", false);
    let service = part(service, Stage::Runners, "fails", true);
    let service = part(service, Stage::Servers, "server", false);
    let error = service.run(std::future::pending()).await.unwrap_err();
    let expected = format!("the runner: {}", StoreError::Unavailable);
    assert_eq!(error.to_string(), expected);
    assert_eq!(*said.lock().unwrap(), ["server", "runner", "last"]);

    said.lock().unwrap().clear();
    let service = part(Service::new(), Stage::Last, "last", false);
    let service = part(service, Stage::Servers, "server", false);
    let service = service.part(Stage::Runners, Duration::ZERO, async |_| panic!("a bug"));
    let ended = tokio::spawn(service.run(std::future::pending())).await;
    let panic = ended.unwrap_err().into_panic();
    assert_eq!(panic.downcast_ref::<&str>(), Some(&"a bug"));
    assert_eq!(*said.lock().unwrap(), ["server", "last"]);
}

#[tokio::test]
async fn svc_003_how_long_it_can_take() {
    let seconds = Duration::from_secs;
    let client = Client::new(MemoryStore::new());
    let runner = |grace| Runner::new(&client, (), Flows::new()).grace(seconds(grace));
    let server = |limit| {
        let server = Server::bind(([127, 0, 0, 1], 0), Routes::<()>::new()).unwrap();
        server.finish_within(seconds(limit))
    };
    assert_eq!(runner(7).longest_stop(), seconds(7 + 15));
    let service = Service::new()
        .server(server(20))
        .server(server(3).health(&Health::new()))
        .runner(runner(7))
        .runner(runner(60))
        .last(server(1));
    assert_eq!(service.longest_stop(), seconds(20 + 75 + 1));
    assert_eq!(Service::new().longest_stop(), Duration::ZERO);
    Service::new().run(async {}).await.unwrap();
}

#[tokio::test]
async fn svc_004_a_request_that_waits_for_days() {
    let lives = Lives::new(millis(100));
    let answer = asking(lives.front, "/days");
    while lives.client.explain("asks").await.is_err() {
        sleep(millis(5)).await;
    }
    let since = Instant::now();
    lives.stop.send(()).unwrap();
    lives.ended.await.unwrap().unwrap();
    assert!(since.elapsed() < Duration::from_secs(5));
    assert_eq!(answer.await.unwrap().unwrap_or_default(), "");

    let flows = Flows::new().with(asks());
    let runner = Runner::new(&lives.client, Log::default(), flows);
    let (stop, stopped) = oneshot::channel::<()>();
    let other = tokio::spawn(runner.run(async { _ = stopped.await }));
    lives.client.signal("asks", &ANSWER, &5).await.unwrap();
    let outcome = lives.client.wait(&asks(), "asks").await.unwrap();
    assert_eq!(outcome, Outcome::Ended(End::Completed(5)));
    drop(stop);
    other.await.unwrap().unwrap();
}

#[tokio::test]
async fn svc_005_what_is_ready() {
    let client = Client::new(MemoryStore::new());
    let runner = Runner::new(&client, (), Flows::new());
    let handle = runner.handle();
    client.ready().await.unwrap();
    assert!(handle.ready().await.is_err(), "it does not run yet");
    let (stop, stopped) = oneshot::channel::<()>();
    let running = tokio::spawn(runner.run(async { _ = stopped.await }));
    while handle.ready().await.is_err() {
        sleep(millis(5)).await;
    }
    drop(stop);
    running.await.unwrap().unwrap();
    assert!(handle.ready().await.is_err(), "it has ended");
    let strict = Client::new(MemoryStore::new().tenant_required());
    strict
        .ready()
        .await
        .expect("it is asked for nothing of a tenant");
}

#[tokio::test]
async fn svc_006_a_stream_goes_on_to_its_end() {
    let lives = Lives::new(Duration::from_secs(30));
    let answer = asking(lives.front, "/stream");
    while lives.client.explain("counts").await.is_err() {
        sleep(millis(5)).await;
    }
    lives.stop.send(()).unwrap();
    let answer = answer.await.unwrap().unwrap();
    assert!(answer.contains("data: 1\n\n") && answer.contains("event: end\ndata: 6\n\n"));
    lives.ended.await.unwrap().unwrap();
    let explained = lives.client.explain("counts").await.unwrap();
    assert_eq!(explained.summary.state, crate::Phase::Completed);
}
