//! A room where everybody hears what the others say, for WebSockets.
//!
//! ```text
//! cargo run -p example-room
//! ```
//!
//! Then open <http://localhost:3000/enter/ann> in one browser, and `/enter/bob` in another.

#[cfg(test)]
mod tests;

use ranvier_http::{
    BodyLimit, Contract, Cookie, Cookies, FromRequest, Html, Message, Path, Problem, Redirect,
    Reply, Request, Response, Routes, SecurityScheme, Server, Socket, State, Switched, WebSocket,
    http, terminated,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::RecvError;

/// Everybody who is in it listens here.
struct Room(broadcast::Sender<Said>);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Said {
    by: String,
    text: String,
}

/// What a client says.
#[derive(Deserialize)]
struct Say {
    text: String,
}

/// Who is there. Here everybody is whoever they say: `examples/auth` does it right.
struct Guest(String);

impl FromRequest<Room> for Guest {
    fn describe(contract: &mut Contract) {
        contract.needs([SecurityScheme::cookie("guest")]);
    }

    async fn from_request(request: &mut Request, _: &Arc<Room>) -> Result<Self, Response> {
        let name = Cookies::of(request).get("guest").map(str::to_owned);
        name.map(Self)
            .ok_or_else(|| Problem::new(401, "say who you are").into_response())
    }
}

async fn enter(Path(name): Path<String>) -> (Cookie, Redirect) {
    // Without HTTPS, for this example only.
    (
        Cookie::new("guest", name).without_https(),
        Redirect::to("/"),
    )
}

async fn room(Guest(name): Guest, State(room): State<Room>, asked: WebSocket) -> Switched {
    asked.run(async move |socket| talk(socket, name, &room.0).await)
}

async fn talk(mut socket: Socket, by: String, room: &broadcast::Sender<Said>) {
    let mut heard = room.subscribe();
    loop {
        tokio::select! {
            message = socket.receive() => {
                let Some(message) = message else {
                    // The client has disconnected, or the server is stopping.
                    return;
                };
                let Message::Text(json) = message else {
                    return socket.close(1003, "only text");
                };
                let Ok(Say { text }) = serde_json::from_str(&json) else {
                    return socket.close(4000, "it is not what can be said here");
                };
                let by = by.clone();
                _ = room.send(Said { by, text });
            }
            said = heard.recv() => {
                let said = match said {
                    Ok(said) => said,
                    // The client reads too slowly, and nobody waits for it.
                    Err(RecvError::Lagged(_)) => return socket.close(4001, "too slow"),
                    Err(RecvError::Closed) => return,
                };
                let json = serde_json::to_string(&said).unwrap_or_default();
                if socket.send(json).await.is_err() {
                    return;
                }
            }
        }
    }
}

async fn page(_: Guest) -> Html<&'static str> {
    Html(include_str!("page.html"))
}

async fn script() -> Response {
    let mut script = Response::new(include_str!("room.js").into());
    let kind = http::HeaderValue::from_static("text/javascript");
    let headers = script.headers_mut();
    headers.insert(http::header::CONTENT_TYPE, kind);
    script
}

fn routes() -> Routes<Room> {
    Routes::new()
        .get("/", page)
        .get("/room.js", script)
        .get("/enter/{name}", enter)
        // A message has 2 MiB otherwise.
        .nest(
            "/room",
            Routes::new().get("/", room).policy(BodyLimit(4096)),
        )
        .recommended()
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let room = Arc::new(Room(broadcast::channel(100).0));
    let server = Server::bind(([127, 0, 0, 1], 3000), routes().with_state(room))?;
    server.run(terminated()).await?;
    Ok(())
}
