---
translates: fec32ff1c8de6ac41c0a9c37fb6b058ee4717ccf
title: WebSocket
description: 양쪽이 언제든 메시지를 보낼 수 있는 연결, 그 연결을 열 수 있는 사람, 그리고 연결이 닫히는 방식
---

WebSocket에서는 양쪽이 언제든 메시지를 보낼 수 있습니다. 채팅방, 여러 사람이 함께 편집하는 문서, 게임에 잘 맞습니다. 하지만
가장 먼저 고를 방법은 아닙니다.

| 하려는 일 | 쓸 것 |
|---|---|
| 서버에서 일어나는 일을 브라우저에 보여 주기 | [`Sse`](/ko/guides/http/#서버-전송-이벤트sse). 브라우저가 스스로 다시 연결하고, 이벤트의 타입이 계약에 들어갑니다. |
| 워크플로의 결과나 항목을 하나씩 받기 | 이것도 `Sse`입니다. [결과 스트리밍하기](/ko/guides/streams/)를 보세요. |
| 무언가를 보내고 성공했는지 확인하기 | 요청. 상태 코드가 있고, 안전하게 [두 번 보낼 수](/ko/guides/twice/) 있습니다. |
| 양쪽이 언제든 메시지 보내기 | WebSocket |

WebSocket을 쓰려면 `ranvier-http`의 `websocket` feature가 필요합니다. 예제는 모두가 서로의 메시지를 보는 채팅방입니다.

```sh
cargo run -p example-room
```

한 브라우저에서 `http://localhost:3000/enter/ann`을, 다른 브라우저에서 `/enter/bob`을 엽니다.

## 연결 받아들이기

```rust title="examples/room/src/main.rs" items="room"
async fn room(Guest(name): Guest, State(room): State<Room>, asked: WebSocket) -> Switched {
    asked.run(async move |socket| talk(socket, name, &room.0).await)
}
```

`GET` 핸들러가 `WebSocket`을 인자로 받고, `run`이 응답을 만듭니다. 다른 추출기와 라우트의 정책은 다른 곳에서와 똑같이
동작하므로, 누가 연결을 열 수 있는지는 그것들이 정합니다. 허용되지 않은 클라이언트는 일반 HTTP 응답을 받고, 여기서는
401입니다. 브라우저는 그 응답을 페이지에 넘겨주지 않습니다. 페이지는 연결에 실패했다는 것만 압니다.

이 검사는 연결을 열 때 한 번만 실행됩니다. 세션이 끝나거나 권한이 회수되어도 연결은 유지됩니다. 그것이 문제가 된다면 주기적으로,
또는 중요한 작업을 하기 전에 다시 확인하세요.

## 메시지 주고받기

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

`receive`는 다음 메시지를 반환하고, `send`는 클라이언트가 앞의 메시지를 받을 때까지 기다립니다. 둘 다 `select!` 안에서 쓸 수
있습니다. 기다리는 도중에 drop되어도 잃는 메시지가 없습니다.

- **항상 `receive`로 돌아오세요.** 클라이언트가 보낼 것이 없을 때도 마찬가지입니다. `receive`가 클라이언트의 ping에 응답하고,
  클라이언트에게도 ping을 보냅니다. ping에 대한 응답조차 1분 동안 보내지 않는 클라이언트는 떠난 것으로 봅니다.
- **`None`이 끝입니다.** 핸들러와 달리, 소켓을 다루는 함수는 클라이언트의 연결이 끊겨도 drop되지 않습니다. 그래서 루프 뒤의
  코드도 실행됩니다.
- **너무 느린 클라이언트는 반드시 있습니다.** 다른 클라이언트가 그 클라이언트를 기다리게 하지 마세요. 여기서는 `tokio`의 채널이
  메시지를 100개까지 보관하고, 하나라도 놓친 클라이언트는 연결을 끊어 처음부터 다시 시작하게 합니다.
- 메시지의 의미는 여러분이 정합니다. 메시지는 계약에도 OpenAPI 문서에도 들어가지 않으므로 따로 문서로 남기고, 들어온 메시지는
  요청 본문을 검사하듯 검사하세요. 메시지의 최대 크기는 `BodyLimit`이 정하고, 없으면 2 MiB입니다.

## 다른 사이트의 페이지

브라우저는 어떤 페이지든 어떤 호스트로든 WebSocket을 열 수 있게 하고, 그 호스트의 쿠키를 함께 보냅니다. `fetch`와 달리 CORS 사전
요청(preflight)이 없습니다. 그래서 여기서는 따로 설정하지 않아도 다른 사이트의 페이지가 403을 받습니다. 페이지가 API와
다른 호스트에 있다면 다른 요청에서와 같은 정책으로 허용하세요:
`.policy(OwnSite::only().and("https://app.example.com"))`.

`AnySite`는 모든 페이지의 연결을 허용합니다. 누구나 보아도 되는 데이터나, 첫 메시지로 자신이 누구인지 밝히는 클라이언트를 위한
것입니다. 라우트에 가장 가까운 정책이 우선하므로, `recommended()` 안에 중첩한 그룹에서 `AnySite`를 써도 됩니다.

## 연결 닫기

| 일어나는 일 | 클라이언트가 받는 종료 코드 |
|---|---|
| 함수가 반환되거나 소켓을 drop함 | 1000 |
| `close`를 호출함 | 지정한 코드(직접 정하는 코드는 4000~4999)와 짧은 사유 |
| 서버가 종료됨 | 1001 |
| 메시지가 너무 큼 | 1009 |
| panic이 일어남 | 1011 |
| 연결이 끊김 | 1006. 어느 쪽도 보낸 적 없는 코드입니다 |

서버가 종료될 때 `receive`는 `None`을 반환하고, 그 뒤에 보내는 메시지도 클라이언트에 도착합니다. 서버는 요청을 기다리는 만큼
소켓 함수를 기다린 다음([서버 실행하고 종료하기](/ko/guides/running/#스트림과-오래-걸리는-요청)를 보세요) 연결을 끊습니다. `receive`로
돌아오지 않는 함수가 있으면 배포할 때마다 그만큼 늦어집니다.

배포할 때마다 모든 연결이 닫히므로 클라이언트가 다시 연결해야 합니다. 브라우저는 이 일을 스스로 하지 않습니다. 예제의 스크립트가
다시 연결하는데, 모든 클라이언트가 한꺼번에 몰리지 않도록 시도할 때마다 조금씩 더 오래 기다립니다. 그사이에 오간 메시지는 받지
못합니다. 그래서는 안 된다면 클라이언트가 마지막으로 받은 메시지를 첫 메시지로 보내게 하세요.

## 프로세스가 여럿일 때

이런 채팅방은 한 프로세스의 메모리에 있습니다. 프로세스가 여럿이면, 한 프로세스에 연결된 클라이언트는 다른 프로세스를 거친
메시지를 받지 못합니다. 메시지는 모든 프로세스가 함께 보는 곳을 거쳐야 합니다. 데이터베이스 테이블, PostgreSQL의 `LISTEN`과
`NOTIFY`, 또는 메시지 브로커입니다.

서버 앞의 프록시가 WebSocket을 통과시켜야 합니다. nginx에는 `proxy_http_version 1.1`과 `Upgrade`, `Connection` 헤더가 필요하고,
nginx는 60초 동안 조용한 연결을 끊습니다. 여기서는 30초 동안 조용하면 서버가 ping을 보내므로 그런 일이 없습니다. 이 서버는
HTTP/2 위의 WebSocket을 받지 않습니다. 브라우저가 스스로 HTTP/1.1 연결을 따로 엽니다.

## WebSocket 테스트하기

포트 0으로 서버를 띄워 시스템이 빈 포트를 고르게 하고, `tokio-tungstenite` 같은 클라이언트로 연결합니다. 예제의 테스트가 그렇게
합니다.
