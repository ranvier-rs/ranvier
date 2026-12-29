---
translates: 345e58f61d871bcb593302abbdcd2a4eabcad95a
title: 돌리고 내리기
description: 애플리케이션이 준비되었는지 말하고, 내릴 때 아무것도 잃지 않습니다
sidebar:
  order: 11
---

애플리케이션은 새 버전이 올 때마다 내려갑니다. 순서가 틀리면 요청이 끊기거나 단계가 사람을 기다리게 됩니다. `Service`는 프로세스의
서버와 runner를 함께 가지고 있다가 옳은 순서로 끝냅니다.

```rust title="examples/order/src/main.rs" items="service main"
/// Everything that runs, and the address at which it answers.
fn service(
    client: &Client<MemoryStore>,
    shop: Shop,
    address: SocketAddr,
) -> std::io::Result<(Service, SocketAddr)> {
    let (runner, api) = build(client, shop);
    let health = Health::new()
        .check("store", client.clone())
        .check("runner", runner.handle());
    let routes = routes().nest("/", health.routes());
    let server = Server::bind(address, routes.with_state(api))?
        .health(&health)
        // Nothing is in front of the example that has to notice its end.
        .notice(Duration::ZERO);
    let address = server.address();
    Ok((Service::new().server(server).runner(runner), address))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error + Send + Sync>> {
    // This one forgets the orders when it stops: a shop would use `PgStore`.
    let client = Client::new(MemoryStore::new());
    let (service, _) = service(&client, Shop::open(), ([127, 0, 0, 1], 3000).into())?;
    Ok(service.run(terminated()).await?)
}
```

`terminated()`가 말할 때 멈춥니다. Ctrl-C이거나, systemd와 Docker와 Kubernetes가 보내는 `SIGTERM`입니다.

| | 일어나는 일 | 얼마나 |
|---|---|---|
| 1 | 준비되지 않았다고 말하면서 답은 계속한다. 앞에 있는 것이 다음 요청을 다른 곳으로 보낸다 | `Server::notice`, 5초 |
| 2 | 서버가 요청을 더 받지 않고, 받은 것에는 답한다. 요청이 실행을 기다릴 수 있으므로 runner는 계속 간다 | `Server::finish_within`, 30초 |
| 3 | runner가 더 시작하지 않고, 하던 단계를 마친다 | `Runner::grace`. 되풀이하면 안 되는 단계 가운데 가장 긴 것만큼 |
| 4 | 운영용 서버처럼 `Service::last`에 준 서버가 멈춘다 | 그 서버의 시간 |

그때까지 끝나지 않은 실행을 잃지 않습니다. 다른 runner가 이어 가거나, 이 runner가 다시 떠서 이어 갑니다.

어느 하나가 오류로 끝나도 똑같이 하고, `run`이 그 오류를 돌려줍니다. runner가 없으면 `Server` 혼자 앞의 둘을 합니다:
`server.run(terminated())`.

## 얼마나 걸려도 되는지

프로세스를 내리는 쪽은 너무 오래 걸리면 강제로 끝냅니다. `longest_stop()`이 주어야 할 시간이고, 서비스가 뜰 때 log에도 나옵니다.
그보다 길게 말하세요.

| | |
|---|---|
| Kubernetes | `terminationGracePeriodSeconds`. 정하지 않으면 30초이고, 아무것도 바꾸지 않은 서비스에 필요할 수 있는 50초보다 짧다 |
| Compose | `stop_grace_period`. 정하지 않으면 10초 |
| systemd | `TimeoutStopSec`. 정하지 않으면 90초 |

## 연결을 이어 두는 클라이언트

30초 동안 클라이언트가 아무것도 묻지 않거나 답을 받아 가지 않으면 연결을 닫습니다. 앞에 proxy가 있으면 쓰지 않는 연결을 proxy가 먼저
닫게 하세요. 그러지 않으면 이쪽이 닫는 순간에 요청을 보낼 수 있습니다. nginx라면 `upstream`에 `keepalive_timeout 20s`를 둡니다.

동시에 열 수 있는 연결은 10,000개이고 `Server::connections`로 바꿉니다. 그다음 것은 기다립니다. 시스템이 허락하는 열린 파일의 수는 이보다
커야 합니다. systemd에서는 `LimitNOFILE`, Compose에서는 `ulimits`입니다.

## 준비되었는지

`Health`에는 경로가 둘 있습니다.

- `/livez`는 프로세스가 답하는 동안 200입니다. 답하지 않으면 다시 띄우세요.
- `/readyz`는 모든 검사가 좋으면 200, 아니면 503입니다. 그때는 요청을 보내지 말고, 다시 띄우지는 마세요. 그런다고 데이터베이스가
  돌아오지 않습니다.

client는 저장소가 답하는지를, runner의 handle은 runner가 도는지를 검사합니다. 여러분의 검사는 `Result`를 돌려주는 async closure이거나
`Check`를 구현한 타입입니다. 그것이 없으면 아무 답도 할 수 없는 것만 검사하세요. 애플리케이션의 모든 사본이 같은 데이터베이스를 보므로,
아무도 준비되지 않았다고 하면 답하는 곳이 하나도 없습니다.

답에는 검사의 이름과 좋은지만 있고 까닭은 없습니다. 까닭은 log에 있습니다. 검사는 많아야 1초에 한 번 합니다.

Kubernetes에서는 `notice`보다 짧은 간격으로 물으세요.

```yaml
readinessProbe:
  httpGet: { path: /readyz, port: 8080 }
  periodSeconds: 2
  failureThreshold: 1
livenessProbe:
  httpGet: { path: /livez, port: 8080 }
terminationGracePeriodSeconds: 90 # pod의 것
```

애플리케이션 앞에 아무것도 없으면 예제처럼 `notice`를 0으로 하세요.

## 끝이 없는 것

일어나는 대로 보내는 소식이나 사람을 기다리는 요청은 끊길 때까지 계속됩니다. `Stopping`을 받는 handler는 서버가 요청을 더 받지 않게
될 때 그것을 압니다.

```rust title="examples/hello/src/main.rs" items="news"
/// Every book that is placed from now on.
async fn news(State(shelf): State<Shelf>, stopping: Stopping) -> Sse<Placed> {
    let mut news = shelf.news.subscribe();
    let news = Sse::new(async move |events| {
        loop {
            match news.recv().await {
                Ok(placed) => events.send(Event::new(placed)).await,
                // Whoever takes them too slowly misses some.
                Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => return,
            }
        }
    });
    news.until(stopping)
}
```

서버는 `Stopping`을 가지고 있는 것을 기다립니다. handler가 시작한 task도 그렇습니다. 그래서 그런 task가 일을 마치게 하는 데 쓸 수 있고,
어디에 넣어 두고 잊으면 안 됩니다.

끝이 있는 이벤트에는 `until`을 쓰지 마세요. [스트림을 내보내는 워크플로](/ko/guides/streams/)가 그렇습니다. 읽는 사람이 떠난 실행은
취소되고 한 일을 되돌립니다. 30초보다 오래 걸리면 `finish_within`을 바꾸세요.

## 시간의 한도

묶음에 `.policy(TimeLimit(Duration::from_secs(10)))`을 두면 handler가 더 오래 걸릴 때 503으로 답합니다. handler는 기다리던 자리에서
버려집니다. 클라이언트가 떠날 때도 그렇습니다. 그 handler가 시작한 실행은 계속 갑니다.

## HTTPS와 HTTP/2

대개는 앞에 있는 proxy가 이 일을 합니다. proxy가 없다면 이렇게 합니다.

- feature `tls`가 있으면 `server.tls(Tls::files("cert.pem", "key.pem")?)`가 HTTPS로 말합니다. 새로 받은 인증서는 다시 띄우지 않아도 1분
  안에 쓰입니다.
- feature `http2`가 있으면 클라이언트가 HTTPS에서 HTTP/2를 고르거나 처음부터 HTTP/2로 말할 수 있습니다. gRPC 서버에 필요합니다.
