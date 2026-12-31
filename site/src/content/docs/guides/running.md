---
title: Running and shutting down a server
description: Report whether the application is ready, and shut it down without losing requests or executions
---

An application is stopped every time you deploy a new version. If its parts shut down in the wrong order, requests are
cut off, or steps are interrupted and have to wait for an operator. A `Service` holds the servers and runners of a
process and shuts them down in the right order:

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

Shutdown begins when `terminated()` completes: on Ctrl-C, or on `SIGTERM`, the signal that systemd, Docker and
Kubernetes send.

| Phase | What happens | How long (default) |
|---|---|---|
| 1 | `/readyz` reports that the application is not ready, but the application keeps handling requests. The load balancer in front of it sends new requests to another instance. | `Server::notice`, 5 seconds |
| 2 | The servers accept no new requests and finish the ones in progress. The runners keep running, since a request may be waiting for an execution. | `Server::finish_within`, 30 seconds |
| 3 | The runners start nothing new and finish the steps in progress. | `Runner::grace`, the longest timeout of a side effect that must not be repeated |
| 4 | The servers added with `Service::last`, such as one for operators, shut down. | Each server's own limits |

An execution that has not finished by then is not lost: another runner continues it, or this runner does when it starts
again.

The same sequence runs if one of the servers or runners exits with an error, and `run` returns that error. Without a
runner, a `Server` handles the first two phases by itself: `server.run(terminated())`.

## Shutdown timeouts

Whatever stops the process kills it if shutdown takes too long. `longest_stop()` returns how long shutdown can take; the
service also logs it at startup. Set a longer timeout than that:

| Platform | Setting |
|---|---|
| Kubernetes | `terminationGracePeriodSeconds`, 30 seconds by default, which is less than the 50 seconds that a service with default settings may need |
| Compose | `stop_grace_period`, 10 seconds by default |
| systemd | `TimeoutStopSec`, 90 seconds by default |

## Idle connections and connection limits

The server closes a connection if the client sends no request on it for 30 seconds, or reads none of a response for 30
seconds. If a proxy is in front, make it close idle connections sooner than that. Otherwise the proxy may send a request
at the very moment the server closes the connection. In nginx, for example, set `keepalive_timeout 20s` in the
`upstream` block.

The server accepts at most 10,000 connections at the same time, or the number set with `Server::connections`. Further
connections wait. The system's limit on open files must be higher: `LimitNOFILE` in systemd, `ulimits` in Compose.

## Health checks

`Health` has two routes:

- `/livez` returns 200 as long as the process responds. If it does not respond, restart the process.
- `/readyz` returns 200 if every check passes, and 503 if not. Stop sending requests to the instance then, but do not
  restart it: a restart does not bring a database back.

A `Client` checks whether its store responds, and a runner's handle checks whether the runner is running. Your own check
is an async closure that returns a `Result`, or a type that implements `Check`. Check only what the application cannot
serve any request without: all instances use the same database, so if a check fails on all of them, nothing responds
at all.

The response lists the name of each check and whether it passed, but not why it failed; the reason is in the log. The
checks run at most once a second.

In Kubernetes, probe readiness more often than the notice lasts:

```yaml
readinessProbe:
  httpGet: { path: /readyz, port: 8080 }
  periodSeconds: 2
  failureThreshold: 1
livenessProbe:
  httpGet: { path: /livez, port: 8080 }
terminationGracePeriodSeconds: 90 # in the Pod spec
```

If there is no load balancer or proxy in front of the application, set the notice to zero, as the example does.

## Streams and long requests

Event streams that send news as it happens, and requests that wait for an operator, would go on until they are cut off.
A handler that takes a `Stopping` is notified when the server stops accepting requests:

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

The server waits for everything that holds a `Stopping`, including a task that a handler has spawned. So you can use it
to let such a task finish its work, but do not store it anywhere long-lived, or shutdown waits for it until the limit.

Do not use `until` for events that end on their own, such as those of a [workflow that streams results](/guides/streams/):
an execution whose reader disconnects is cancelled, and its completed steps are undone (compensated). If such streams
take longer than 30 seconds, increase `finish_within` instead.

## Request timeouts

With `.policy(TimeLimit(Duration::from_secs(10)))` on a group, the response is a 503 if a handler takes longer. The
handler is dropped at the point where it is waiting, just as when the client disconnects. An execution that it has
already started continues.

## HTTPS and HTTP/2

In most deployments, a proxy in front of the application handles this. Without one:

- With the Cargo feature `tls`, `server.tls(Tls::files("cert.pem", "key.pem")?)` serves HTTPS. A renewed certificate is
  used within about a minute, without a restart.
- With the feature `http2`, clients can negotiate HTTP/2 over HTTPS, or start with HTTP/2 directly, also without TLS (`h2c`).
  A gRPC server needs this.
