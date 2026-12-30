---
title: WebSockets
description: A connection on which both sides say something whenever they want to, who may open one, and how it ends
---

On a WebSocket both sides send messages whenever they want to. That is right for a room where people talk, a document that
several change, or a game. It is not the first thing to reach for:

| You want | Take |
|---|---|
| The browser to see what happens on the server | [`Sse`](/guides/http/#events-as-they-happen). A browser connects anew by itself, and the type of the events is in the contract. |
| The result of a workflow, or its items one by one | An `Sse` too, see [Streams](/guides/streams/). |
| To send something, and to know what became of it | A request. It has a status, and can be [sent twice](/guides/twice/). |
| Both sides to speak at any time | A WebSocket |

It is in the feature `websocket` of `ranvier-http`. The example is a room where everybody hears what the others say:

```sh
cargo run -p example-room
```

Open `http://localhost:3000/enter/ann` in one browser, and `/enter/bob` in another.

## Opening one

```rust title="examples/room/src/main.rs" items="room"
async fn room(Guest(name): Guest, State(room): State<Room>, asked: WebSocket) -> Switched {
    asked.run(async move |socket| talk(socket, name, &room.0).await)
}
```

A handler for `GET` takes a `WebSocket`, and `run` makes the answer. The other arguments and the policies of the route are the same
as everywhere, so they say who may open one. Whoever may not gets an answer like any other, here a 401. A browser does not show
it to the page: that only learns that there is no connection.

They are asked once. A connection goes on although the session has ended or a right was taken away: if that matters, look
again from time to time, or before what counts.

## Talking

```rust title="examples/room/src/main.rs" items="talk"
async fn talk(mut socket: Socket, by: String, room: &broadcast::Sender<Said>) {
    let mut heard = room.subscribe();
    loop {
        tokio::select! {
            message = socket.receive() => {
                let Some(message) = message else {
                    // The client has gone, or the server stops.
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
                    // It takes less than is said, and nobody waits for it.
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

`receive` gives the next message, and `send` waits until the client has taken those before it. Both can be in a `select!`:
nothing is lost if one of them is dropped where it waits.

- **Always come back to `receive`,** also if the client has nothing to say. It answers when the client asks whether somebody is there,
  and asks the client in turn. One that says nothing for a minute, not even that, is gone.
- **`None` is the end.** Unlike a handler, what talks is not dropped when the client goes away: what comes after the loop is done.
- **Somebody will be too slow.** Never let the others wait for them. Here the channel of `tokio` keeps 100 messages, and whoever
  misses one is sent away, and starts anew.
- What a message means is yours. It is in no contract and in no document for clients, so write it down, and check what arrives as you
  would check a body. `BodyLimit` says how large one can be, 2 MiB if there is none.

## Pages of other sites

A browser lets every page open a WebSocket to every host, and sends the cookies of that host along. Nothing asks first, as it does
for a `fetch`. So a page of another site gets a 403 here, without you doing anything for it. If your page has another host than
your API, name it with the same policy as for other requests,
`.policy(OwnSite::only().and("https://app.example.com"))`.

`AnySite` lets every page in. It is for what everybody may see, or for clients that say with their first message who they are.
The policy that is closest to the route counts, so it can be inside of `recommended()`.

## How it ends

| Who | What the client sees |
|---|---|
| What talks returns, or drops the socket | 1000 |
| It calls `close` | Your code, from 4000 to 4999, and a few words |
| The server stops | 1001 |
| A message is too large | 1009 |
| Something panics | 1011 |
| The connection breaks | 1006, which nobody has sent |

When the server stops, `receive` gives `None`, and what you send then still arrives. The server waits for what talks as long as
for a request, see [Running a server](/guides/running/#what-has-no-end), and then cuts it off. Something that never comes back to
`receive` holds up every deployment for that long.

Every deployment ends all of them, so clients have to connect anew. A browser does not do that by itself: the script of the example
does, and waits a little longer each time, so that not everybody comes at the same moment. What was said in between is lost to them.
If it must not be, let the client say with its first message what it has last seen.

## Several processes

A room like this is in the memory of one process. With several, those in one do not hear those in the other. What happens has to go
through something that all of them see: a table, `LISTEN` and `NOTIFY` of PostgreSQL, or a broker.

A proxy in front has to let WebSockets through. nginx needs `proxy_http_version 1.1` and the headers `Upgrade` and `Connection`, and
cuts what is silent for 60 seconds. Here somebody says something every 30. Over HTTP/2 there are none: browsers open a connection of
its own with HTTP/1.1 by themselves.

## Testing it

Start a server at the port 0, and talk to it with a client such as `tokio-tungstenite`. The tests of the example do that.
