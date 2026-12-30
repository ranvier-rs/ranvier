use super::*;
use futures_util::{SinkExt as _, StreamExt as _};
use std::net::SocketAddr;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::oneshot;
use tokio_tungstenite::tungstenite::{Error, Message as Frame};
use tokio_tungstenite::{WebSocketStream, client_async};

type Client = WebSocketStream<TcpStream>;

async fn come(address: SocketAddr, cookie: &str) -> Result<Client, u16> {
    let request = http::Request::get(format!("ws://{address}/room"))
        .header("host", address.to_string())
        .header("connection", "upgrade")
        .header("upgrade", "websocket")
        .header("sec-websocket-version", "13")
        .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
        .header("cookie", cookie);
    let stream = TcpStream::connect(address).await.unwrap();
    match client_async(request.body(()).unwrap(), stream).await {
        Ok((client, _)) => Ok(client),
        Err(Error::Http(answer)) => Err(answer.status().as_u16()),
        Err(error) => panic!("{error}"),
    }
}

async fn say(client: &mut Client, text: &str) {
    let json = serde_json::json!({ "text": text }).to_string();
    client.send(Frame::text(json)).await.unwrap();
}

/// What is heard next, or why it is over.
async fn hear(client: &mut Client) -> Result<(String, String), u16> {
    let next = tokio::time::timeout(Duration::from_secs(10), client.next()).await;
    match next.unwrap().unwrap().unwrap() {
        Frame::Text(json) => {
            let said: Said = serde_json::from_str(&json).unwrap();
            Ok((said.by, said.text))
        }
        Frame::Close(Some(why)) => Err(why.code.into()),
        other => panic!("{other}"),
    }
}

#[tokio::test]
async fn everybody_hears_everybody() {
    let room = Arc::new(Room(broadcast::channel(100).0));
    let endpoint = routes().with_state(room.clone());
    let server = Server::bind(([127, 0, 0, 1], 0), endpoint).unwrap();
    let address = server.address();
    let (stop, stopped) = oneshot::channel::<()>();
    let server = tokio::spawn(server.run(async { _ = stopped.await }));

    assert_eq!(come(address, "").await.unwrap_err(), 401);
    let mut ann = come(address, "guest=ann").await.unwrap();
    // Whoever has heard themselves is in the room.
    say(&mut ann, "is anybody here?").await;
    let heard = hear(&mut ann).await.unwrap();
    assert_eq!(heard, ("ann".into(), "is anybody here?".into()));
    let mut bob = come(address, "guest=bob").await.unwrap();
    say(&mut bob, "I am").await;
    for client in [&mut ann, &mut bob] {
        assert_eq!(hear(client).await, Ok(("bob".into(), "I am".into())));
    }

    for (said, code) in [
        (Frame::text("{}"), 4000),
        (Frame::binary("{}"), 1003),
        (Frame::text("x".repeat(5000)), 1009),
    ] {
        let mut other = come(address, "guest=eve").await.unwrap();
        other.send(said).await.unwrap();
        assert_eq!(hear(&mut other).await, Err(code));
    }

    stop.send(()).unwrap();
    for client in [&mut ann, &mut bob] {
        assert_eq!(hear(client).await, Err(1001));
        assert!(client.next().await.is_none());
    }
    server.await.unwrap().unwrap();
    assert_eq!(room.0.receiver_count(), 0);
}
