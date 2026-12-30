//! `cargo run --release -p bench -- http`: requests a second to an endpoint that
//! does nothing, of `ranvier-http` and of axum.
//!
//! The server is a process of its own with two threads, so that it is what
//! limits the number and not the clients. The two take turns, because the speed
//! of a machine changes with time.

use axum::serve::ListenerExt;
use std::io::{BufRead, BufReader};
use std::net::SocketAddr;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const CONNECTIONS: usize = 64;
const ROUND: Duration = Duration::from_secs(3);
const ROUNDS: usize = 5;
/// In percent. Less than that is a defect.
const LEAST: f64 = 80.0;

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn main() -> Result {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match arguments[..] {
        ["http"] => compare(),
        ["serve", which] => threads(2)?.block_on(serve(which)),
        _ => Err("bench http".into()),
    }
}

fn threads(count: usize) -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(count)
        .enable_all()
        .build()
}

#[allow(clippy::print_stdout)]
async fn serve(which: &str) -> Result {
    let address = SocketAddr::from(([127, 0, 0, 1], 0));
    if which == "axum" {
        let listener = tokio::net::TcpListener::bind(address).await?;
        println!("{}", listener.local_addr()?);
        let routes = axum::Router::new().route("/", axum::routing::get(async || axum::Json("ok")));
        axum::serve(
            listener.tap_io(|stream| _ = stream.set_nodelay(true)),
            routes,
        )
        .await?;
    } else {
        let routes = ranvier_http::Routes::new().get("/", async || ranvier_http::Json("ok"));
        let server = ranvier_http::Server::bind(address, routes)?;
        println!("{}", server.address());
        server.run(std::future::pending()).await?;
    }
    Ok(())
}

#[allow(clippy::print_stdout)]
fn compare() -> Result {
    let mut speeds = [Vec::new(), Vec::new()];
    for _ in 0..ROUNDS {
        for (which, speeds) in ["ranvier-http", "axum"].into_iter().zip(&mut speeds) {
            let speed = measure(which)?;
            println!("{which:>12} {speed:>8.0}/s");
            speeds.push(speed);
        }
    }
    let [ours, theirs] = speeds.map(|mut speeds| {
        speeds.sort_by(f64::total_cmp);
        speeds[ROUNDS / 2]
    });
    let share = 100.0 * ours / theirs;
    println!("ranvier-http has {share:.0}% of axum (medians)");
    if share < LEAST {
        return Err(format!("it has to be {LEAST:.0}%").into());
    }
    Ok(())
}

fn measure(which: &str) -> Result<f64> {
    let mut server = Command::new(std::env::current_exe()?)
        .args(["serve", which])
        .stdout(Stdio::piped())
        .spawn()?;
    let mut address = String::new();
    if let Some(output) = server.stdout.take() {
        BufReader::new(output).read_line(&mut address)?;
    }
    let address = address.trim().parse()?;
    let speed = threads(6)?.block_on(load(address));
    server.kill()?;
    server.wait()?;
    speed
}

async fn load(address: SocketAddr) -> Result<f64> {
    let answers = Arc::new(AtomicU64::new(0));
    let mut clients = tokio::task::JoinSet::new();
    for _ in 0..CONNECTIONS {
        let stream = TcpStream::connect(address).await?;
        clients.spawn(ask(stream, answers.clone()));
    }
    tokio::time::sleep(ROUND / 6).await;
    let (before, since) = (answers.load(Ordering::Relaxed), Instant::now());
    tokio::time::sleep(ROUND).await;
    let count = answers.load(Ordering::Relaxed) - before;
    if let Some(ended) = clients.try_join_next() {
        ended??;
    }
    #[allow(clippy::cast_precision_loss)]
    Ok(count as f64 / since.elapsed().as_secs_f64())
}

/// One request after the other.
async fn ask(mut stream: TcpStream, answers: Arc<AtomicU64>) -> Result {
    stream.set_nodelay(true)?;
    let mut answer = [0; 1024];
    loop {
        stream
            .write_all(b"GET / HTTP/1.1\r\nhost: localhost\r\naccept: */*\r\n\r\n")
            .await?;
        let mut length = 0;
        while !answer[..length].ends_with(b"\r\n\r\n\"ok\"") {
            let more = stream.read(&mut answer[length..]).await?;
            if more == 0 {
                return Err("the server ended the connection".into());
            }
            length += more;
        }
        answers.fetch_add(1, Ordering::Relaxed);
    }
}
