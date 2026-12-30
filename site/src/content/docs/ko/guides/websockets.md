---
translates: 43ffa40444dfc48556e58207127e4530174ec33c
title: WebSocket
description: 양쪽이 아무 때나 말하는 연결, 누가 열 수 있는지, 그리고 어떻게 끝나는지
---

WebSocket에서는 양쪽이 아무 때나 메시지를 보냅니다. 여럿이 대화하는 방, 여럿이 함께 고치는 문서, 게임에 맞습니다. 하지만 가장
먼저 집을 도구는 아닙니다.

| 하려는 일 | 쓸 것 |
|---|---|
| 서버에서 일어나는 일을 브라우저가 본다 | [`Sse`](/ko/guides/http/#일어나는-대로-보내기). 브라우저가 스스로 다시 연결하고, 이벤트의 타입이 계약에 있습니다. |
| 워크플로의 결과나, 항목을 하나씩 받는다 | 이것도 `Sse`입니다. [스트림](/ko/guides/streams/)을 보세요. |
| 무엇을 보내고 어떻게 되었는지 안다 | 요청. 상태 코드가 있고, [두 번 보내도](/ko/guides/twice/) 됩니다. |
| 양쪽이 아무 때나 말한다 | WebSocket |

`ranvier-http`의 feature `websocket`에 있습니다. 예제는 모두가 서로의 말을 듣는 방입니다.

```sh
cargo run -p example-room
```

한 브라우저에서 `http://localhost:3000/enter/ann`을, 다른 브라우저에서 `/enter/bob`을 엽니다.

## 연다

```rust title="examples/room/src/main.rs" items="room"
async fn room(Guest(name): Guest, State(room): State<Room>, asked: WebSocket) -> Switched {
    asked.run(async move |socket| talk(socket, name, &room.0).await)
}
```

`GET`의 handler가 `WebSocket`을 인자로 받고, `run`이 응답을 만듭니다. 다른 인자와 route의 정책은 다른 곳과 똑같으므로, 누가 열 수
있는지는 그것들이 정합니다. 열 수 없는 사람은 여느 요청과 같은 응답을 받고, 여기서는 401입니다. 브라우저는 그것을 페이지에
보여 주지 않습니다. 페이지는 연결되지 않았다는 것만 압니다.

묻는 것은 한 번뿐입니다. 세션이 끝나거나 권한을 빼앗겨도 연결은 이어집니다. 그것이 문제가 된다면 이따금, 또는 중요한 일을 하기
전에 다시 확인하세요.

## 대화한다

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

`receive`는 다음 메시지를 주고, `send`는 클라이언트가 앞의 것을 받을 때까지 기다립니다. 둘 다 `select!`에 넣을 수 있습니다. 기다리다
버려져도 잃는 것이 없습니다.

- **언제나 `receive`로 돌아오세요.** 클라이언트가 할 말이 없는 경우에도 그렇습니다. 누가 있느냐는 클라이언트의 물음에 답하고
  클라이언트에게 되묻는 일을 `receive`가 합니다. 1분 동안 그 답조차 없으면 떠난 것입니다.
- **`None`이 끝입니다.** handler와 달리, 대화하는 코드는 클라이언트가 떠나도 버려지지 않습니다. loop 뒤에 적은 일이 실행됩니다.
- **누군가는 너무 느립니다.** 다른 사람들이 그 사람을 기다리게 하지 마세요. 여기서는 `tokio`의 channel이 메시지를 100개까지 가지고
  있고, 하나라도 놓친 사람은 내보내서 새로 시작하게 합니다.
- 메시지의 뜻은 응용이 정합니다. 계약에도 클라이언트를 위한 문서에도 없으므로 따로 적어 두고, 들어온 것은 본문을 확인하듯
  확인하세요. 크기의 한도는 `BodyLimit`이 정하고, 없으면 2 MiB입니다.

## 다른 사이트의 페이지

브라우저는 어떤 페이지든 어떤 호스트로든 WebSocket을 열게 두고, 그 호스트의 cookie를 함께 보냅니다. `fetch`와 달리 먼저 물어보는
절차가 없습니다. 그래서 다른 사이트의 페이지는 따로 아무것도 하지 않아도 403을 받습니다. 페이지의 호스트가 API와 다르면 다른
요청에서와 같은 정책으로 이름을 적습니다:
`.policy(OwnSite::only().and("https://app.example.com"))`.

`AnySite`는 모든 페이지를 들입니다. 누구나 보아도 되는 것이나, 첫 메시지로 누구인지를 말하는 클라이언트를 위한 것입니다. route에
가장 가까운 정책이 정하므로 `recommended()` 안에 두어도 됩니다.

## 어떻게 끝나는가

| 누가 | 클라이언트가 보는 것 |
|---|---|
| 대화하는 코드가 끝나거나 socket을 버린다 | 1000 |
| `close`를 부른다 | 4000부터 4999까지에서 고른 코드와 짧은 말 |
| 서버가 멈춘다 | 1001 |
| 메시지가 너무 크다 | 1009 |
| panic한다 | 1011 |
| 연결이 끊긴다 | 1006. 누가 보낸 것이 아닙니다 |

서버가 멈출 때 `receive`가 `None`을 주고, 그때 보내는 것은 아직 도착합니다. 서버는 대화하는 코드를 요청과 같은 시간만큼 기다린
다음([서버 돌리기](/ko/guides/running/)를 보세요) 끊습니다. `receive`로 돌아오지 않는 코드는 배포할 때마다 그 시간을 다 쓰게 합니다.

배포는 모든 연결을 끝내므로 클라이언트가 다시 연결해야 합니다. 브라우저가 스스로 해 주지 않습니다. 예제의 스크립트가 그 일을
하고, 모두가 한꺼번에 오지 않도록 기다리는 시간을 조금씩 늘립니다. 그사이에 오간 말은 듣지 못합니다. 그래서는 안 된다면
클라이언트가 첫 메시지로 마지막에 본 것을 말하게 하세요.

## 프로세스가 여럿일 때

이런 방은 한 프로세스의 메모리에 있습니다. 여럿이면 다른 프로세스에 연결된 사람의 말이 들리지 않습니다. 모두가 보는 것을 거쳐야
합니다. 표 하나, PostgreSQL의 `LISTEN`과 `NOTIFY`, 또는 broker입니다.

앞에 있는 proxy가 WebSocket을 통과시켜야 합니다. nginx에는 `proxy_http_version 1.1`과 header `Upgrade`, `Connection`이 필요하고, 60초
동안 조용한 연결은 끊깁니다. 여기서는 30초마다 어느 쪽인가 말을 합니다. HTTP/2 위에서는 열리지 않습니다. 브라우저가 스스로
HTTP/1.1 연결을 따로 엽니다.

## 시험하기

port 0에서 서버를 띄우고 `tokio-tungstenite` 같은 클라이언트로 대화합니다. 예제의 시험이 그렇게 합니다.
