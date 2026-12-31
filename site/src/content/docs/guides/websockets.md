---
title: WebSockets
description: A connection on which both sides can send messages at any time, who can open one, and how it closes
---

On a WebSocket, both sides can send messages at any time. That suits a chat room, a document that several people edit,
or a game. It should not be your first choice:

| You want | Use |
|---|---|
| The browser to see what happens on the server | [`Sse`](/guides/http/#server-sent-events). A browser reconnects by itself, and the type of the events is in the contract. |
| The result of a workflow, or its items one by one | `Sse` as well; see [Streaming results](/guides/streams/). |
| To send something and know whether it worked | A request. It has a status code, and can safely be [sent twice](/guides/twice/). |
| Both sides to send at any time | A WebSocket |

WebSockets need the `websocket` feature of `ranvier-http`. The example is a chat room where everyone sees what the
others write:

```sh
cargo run -p example-room
```

Open `http://localhost:3000/enter/ann` in one browser, and `/enter/bob` in another.

## Accepting a connection

```rust title="examples/room/src/main.rs" items="room"
async fn room(Guest(name): Guest, State(room): State<Room>, asked: WebSocket) -> Switched {
    asked.run(async move |socket| talk(socket, name, &room.0).await)
}
```

A `GET` handler takes a `WebSocket` argument, and `run` builds the response. The other extractors and the policies of
the route work as they do everywhere else, so they decide who can open a connection. A client that is not allowed gets
an ordinary HTTP response, here a 401. A browser does not pass that response to the page: the page only learns that
the connection failed.

These checks run once, when the connection opens. The connection stays open even if the session ends or a permission
is revoked. If that matters, check again from time to time, or before anything important.

## Sending and receiving

```rust title="examples/room/src/main.rs" items="talk"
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
```

`receive` returns the next message, and `send` waits until the client has received the earlier messages. Both can be
used in a `select!`: nothing is lost if one of them is dropped while it waits.

- **Always go back to `receive`,** even if the client has nothing to send. `receive` answers the client's pings and sends
  pings of its own. A client that sends nothing for a minute, not even a reply to a ping, is considered gone.
- **`None` means the end.** Unlike a handler, the function that runs the socket is not dropped when the client
  disconnects, so the code after the loop still runs.
- **Some client will be too slow.** Never make the others wait for it. Here the `tokio` channel keeps 100 messages, and a
  client that misses one is disconnected and has to start again.
- The meaning of a message is up to you. Messages are not in the contract or in the OpenAPI document, so document them
  yourself, and check what arrives as you would check a request body. `BodyLimit` sets the largest message size,
  2 MiB if there is none.

## Pages on other sites

A browser lets any page open a WebSocket to any host, and sends that host's cookies along. Unlike for a `fetch`, there
is no CORS preflight request first. So here a page on another site gets a 403, without you doing anything. If your page
is on a different host than your API, allow it with the same policy as for other requests,
`.policy(OwnSite::only().and("https://app.example.com"))`.

`AnySite` lets any page connect. It is for public data, or for clients that identify themselves in their first message.
The policy closest to the route wins, so `AnySite` can be used in a group nested inside `recommended()`.

## Closing a connection

| What happens | Close code the client sees |
|---|---|
| The function returns, or drops the socket | 1000 |
| It calls `close` | The code you give (your own codes are 4000 to 4999) and a short reason |
| The server shuts down | 1001 |
| A message is too large | 1009 |
| Something panics | 1011 |
| The connection breaks | 1006, which neither side sent |

When the server shuts down, `receive` returns `None`, and messages you send after that still arrive. The server waits for
the socket function as long as it waits for a request (see
[Running and shutting down a server](/guides/running/#streams-and-long-requests)), and then cuts the connection. A function that
never goes back to `receive` delays every deployment by that long.

Every deployment closes all connections, so clients have to reconnect. A browser does not do that by itself: the
example's script does, and waits a little longer after each attempt, so that not every client reconnects at the same
moment. Messages sent in between are lost to them. If that is not acceptable, let the client send the last message it
saw as its first message.

## Several processes

A room like this lives in the memory of one process. With several processes, clients connected to one process do not
see messages sent through another. Messages have to go through something that all processes share: a database table,
PostgreSQL's `LISTEN` and `NOTIFY`, or a message broker.

A proxy in front of the server has to let WebSockets through. nginx needs `proxy_http_version 1.1` and the `Upgrade`
and `Connection` headers, and closes connections that are silent for 60 seconds. Here the server sends a ping every 30
seconds of silence, so that does not happen. The server does not accept WebSockets over HTTP/2: browsers open a separate
HTTP/1.1 connection for them by themselves.

## Testing WebSockets

Start a server on port 0 so that the system picks a free port, and connect to it with a client such as
`tokio-tungstenite`. The example's tests do that.
