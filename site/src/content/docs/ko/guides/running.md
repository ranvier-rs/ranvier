---
translates: 056f9fa54698f79a7d2f17cfe12af256e799323e
title: 서버 실행하고 종료하기
description: 애플리케이션이 준비되었는지 알리고, 요청이나 실행을 잃지 않고 종료합니다
---

애플리케이션은 새 버전을 배포할 때마다 종료됩니다. 구성 요소가 잘못된 순서로 종료되면 요청이 끊기거나, 단계가 중간에 끊겨
운영자를 기다리게 됩니다. `Service`는 한 프로세스의 서버와 러너(`Runner`)를 함께 관리하다가 올바른 순서로 종료합니다.

```rust title="examples/order/src/main.rs" items="service main"
/// Everything that runs, and the address it listens on.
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
        // No load balancer in front of the example has to notice that it stops.
        .notice(Duration::ZERO);
    let address = server.address();
    Ok((Service::new().server(server).runner(runner), address))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error + Send + Sync>> {
    // This store loses the orders when the process stops. A real shop would use `PgStore`.
    let client = Client::new(MemoryStore::new());
    let (service, _) = service(&client, Shop::open(), ([127, 0, 0, 1], 3000).into())?;
    Ok(service.run(terminated()).await?)
}
```

종료는 `terminated()`가 완료될 때 시작합니다. Ctrl-C를 누르거나, systemd, Docker, Kubernetes가 `SIGTERM`을 보낼 때입니다.

| 단계 | 일어나는 일 | 시간(기본값) |
|---|---|---|
| 1 | `/readyz`가 준비되지 않았다고 알리지만, 애플리케이션은 요청을 계속 처리합니다. 앞단의 로드 밸런서는 새 요청을 다른 인스턴스로 보냅니다. | `Server::notice`, 5초 |
| 2 | 서버가 새 요청을 받지 않고, 처리 중인 요청을 마칩니다. 요청이 실행을 기다리고 있을 수 있으므로 러너는 계속 동작합니다. | `Server::finish_within`, 30초 |
| 3 | 러너가 새 단계를 시작하지 않고, 실행 중인 단계를 마칩니다. | `Runner::grace`, 반복하면 안 되는 부수 효과의 타임아웃 가운데 가장 긴 것 |
| 4 | 운영용 서버처럼 `Service::last`로 추가한 서버가 종료됩니다. | 각 서버의 설정 |

그때까지 끝나지 않은 실행도 잃지 않습니다. 다른 러너가 이어서 실행하거나, 이 러너가 다시 시작된 뒤에 이어서 실행합니다.

서버나 러너 가운데 하나가 오류로 끝나도 같은 순서로 종료하고, `run`이 그 오류를 반환합니다. 러너가 없으면 `Server`가 1, 2단계를
혼자 처리합니다: `server.run(terminated())`.

## 종료 제한 시간

프로세스를 종료하는 쪽은 종료가 너무 오래 걸리면 프로세스를 강제로 끝냅니다. `longest_stop()`은 종료에 걸릴 수 있는 최대 시간을
반환하고, 서비스가 시작할 때 로그에도 이 값이 나옵니다. 제한 시간은 이보다 길게 설정하세요.

| 플랫폼 | 설정 |
|---|---|
| Kubernetes | `terminationGracePeriodSeconds`, 기본값 30초. 기본 설정의 서비스에 필요할 수 있는 50초보다 짧습니다 |
| Compose | `stop_grace_period`, 기본값 10초 |
| systemd | `TimeoutStopSec`, 기본값 90초 |

## 유휴 연결과 연결 수 제한

클라이언트가 30초 동안 연결에서 요청을 보내지 않거나 응답을 전혀 읽어 가지 않으면 서버는 그 연결을 닫습니다. 앞단에 프록시가
있다면 프록시가 유휴 연결을 그보다 먼저 닫게 하세요. 그러지 않으면 서버가 연결을 닫는 바로 그 순간에 프록시가 요청을 보낼 수
있습니다. 예를 들어 nginx라면 `upstream` 블록에 `keepalive_timeout 20s`를 설정합니다.

서버는 동시에 연결을 최대 10,000개까지, 또는 `Server::connections`로 정한 수만큼 받습니다. 그보다 많은 연결은 기다립니다. 시스템의
열린 파일 수 제한은 이보다 커야 합니다. systemd에서는 `LimitNOFILE`, Compose에서는 `ulimits`로 설정합니다.

## 헬스 체크

`Health`에는 라우트가 두 개 있습니다.

- `/livez`는 프로세스가 응답하는 동안 200을 반환합니다. 응답하지 않으면 프로세스를 재시작하세요.
- `/readyz`는 모든 검사를 통과하면 200, 아니면 503을 반환합니다. 그때는 그 인스턴스에 요청을 보내지 말되, 재시작하지는 마세요.
  재시작한다고 데이터베이스가 돌아오지는 않습니다.

`Client`는 저장소가 응답하는지를, 러너의 핸들은 러너가 동작하는지를 검사합니다. 직접 만드는 검사는 `Result`를 반환하는 비동기
클로저이거나 `Check`를 구현한 타입입니다. 그것 없이는 어떤 요청도 처리할 수 없는 의존성만 검사하세요. 모든 인스턴스가 같은
데이터베이스를 쓰므로, 검사가 모든 인스턴스에서 실패하면 응답하는 곳이 하나도 남지 않습니다.

응답에는 검사마다 이름과 통과 여부만 있고, 실패한 이유는 없습니다. 이유는 로그에 남습니다. 검사는 많아야 1초에 한 번 실행됩니다.

Kubernetes에서는 `notice`보다 짧은 간격으로 readiness를 검사하세요.

```yaml
readinessProbe:
  httpGet: { path: /readyz, port: 8080 }
  periodSeconds: 2
  failureThreshold: 1
livenessProbe:
  httpGet: { path: /livez, port: 8080 }
terminationGracePeriodSeconds: 90 # Pod의 설정
```

애플리케이션 앞에 로드 밸런서나 프록시가 없다면 예제처럼 `notice`를 0으로 설정하세요.

## 스트림과 오래 걸리는 요청

일이 생길 때마다 소식을 보내는 이벤트 스트림이나 운영자를 기다리는 요청은 끊길 때까지 계속됩니다. `Stopping`을 받는 핸들러는
서버가 요청을 더 받지 않게 될 때 알림을 받습니다.

```rust title="examples/hello/src/main.rs" items="news"
/// Every book that is placed from now on.
async fn news(State(shelf): State<Shelf>, stopping: Stopping) -> Sse<Placed> {
    let mut news = shelf.news.subscribe();
    let news = Sse::new(async move |events| {
        loop {
            match news.recv().await {
                Ok(placed) => events.send(Event::new(placed)).await,
                // A client that reads too slowly misses some.
                Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => return,
            }
        }
    });
    news.until(stopping)
}
```

서버는 `Stopping`이 모두 해제(drop)될 때까지 기다립니다. 핸들러가 띄운 태스크가 가진 것도 마찬가지입니다. 그래서 그런 태스크가 일을
마치게 하는 데 쓸 수 있지만, 오래 남는 곳에 보관하지는 마세요. 그러면 종료가 제한 시간이 다 될 때까지 기다리게 됩니다.

[결과를 스트리밍하는 워크플로](/ko/guides/streams/)의 이벤트처럼 스스로 끝나는 이벤트에는 `until`을 쓰지 마세요. 읽는 쪽의
연결이 끊긴 실행은 취소되고, 이미 마친 단계는 되돌려집니다(보상). 이런 스트림이 30초보다 오래 걸린다면 그 대신
`finish_within`을 늘리세요.

## 요청 타임아웃

라우트 그룹에 `.policy(TimeLimit(Duration::from_secs(10)))`을 두면, 핸들러가 그보다 오래 걸릴 때 응답은 503입니다. 핸들러는
기다리던 지점에서 버려집니다. 클라이언트의 연결이 끊겼을 때와 같습니다. 그 핸들러가 이미 시작한 실행은 계속됩니다.

## HTTPS와 HTTP/2

대부분의 배포에서는 애플리케이션 앞의 프록시가 이 일을 맡습니다. 프록시가 없다면 이렇게 합니다.

- Cargo feature `tls`를 켜면 `server.tls(Tls::files("cert.pem", "key.pem")?)`로 HTTPS를 제공합니다. 갱신한 인증서는 재시작하지
  않아도 1분쯤 안에 쓰입니다.
- feature `http2`를 켜면 클라이언트가 HTTPS에서 HTTP/2를 협상하거나, TLS 없이도(`h2c`) 처음부터 HTTP/2로 연결할 수 있습니다.
  gRPC 서버에는 이것이 필요합니다.
