---
title: Running and stopping
description: Say whether the application is ready, and let nothing be lost when it stops
sidebar:
  order: 11
---

An application is stopped each time a new version comes. Done in the wrong order, that cuts off requests, or lets
steps wait for a person. A `Service` has the servers and the runners of a process, and ends them in the right one:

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

It stops when `terminated()` says so: on Ctrl-C, or on `SIGTERM`, which is what systemd, Docker and Kubernetes send.

| | What happens | How long |
|---|---|---|
| 1 | The application says that it is not ready, and goes on answering. Whatever is in front of it sends the next requests to another one. | `Server::notice`, 5 seconds |
| 2 | The servers take no more requests, and answer those that are under way. The runners go on, since a request may wait for an execution. | `Server::finish_within`, 30 seconds |
| 3 | The runners begin nothing more, and finish the steps that are under way. | `Runner::grace`, as long as the longest step that must not be repeated |
| 4 | The servers of `Service::last` stop, such as one for operators. | theirs |

An execution that has not ended by then is not lost: another runner goes on with it, or this one when it runs again.

It is the same if one of them ends with an error, and `run` returns that error. Without a runner, a `Server` does the
first two by itself: `server.run(terminated())`.

## How long it may take

Whoever stops the process kills it if it takes too long. `longest_stop()` is the time to give it; it is also in the log
when the service starts. Say more than that:

| | |
|---|---|
| Kubernetes | `terminationGracePeriodSeconds`, 30 if not set, which is less than the 50 seconds that a service with nothing else said may need |
| Compose | `stop_grace_period`, 10 seconds if not set |
| systemd | `TimeoutStopSec`, 90 seconds if not set |

## Clients that keep a connection

A connection is closed if for 30 seconds the client asks for nothing on it, or takes nothing of an answer. If a proxy is in
front, let it close those it does not use earlier than that, or it may send a request at the moment in which this side
closes: `keepalive_timeout 20s` in the `upstream` of nginx, for example.

There are at most 10,000 connections at the same time, or as many as `Server::connections` says. The next ones wait. The
limit of the system for open files has to be higher: `LimitNOFILE` in systemd, `ulimits` in Compose.

## Whether it is ready

`Health` has two routes:

- `/livez` is a 200 as long as the process answers. If it does not, start it anew.
- `/readyz` is a 200 if every check is fine, and a 503 if not. Send it no requests then, but do not start it anew: that
  does not bring a database back.

A client checks whether its store answers, and the handle of a runner whether it runs. Your own check is an async closure
that returns a `Result`, or a type that implements `Check`. Check only without what nothing can be answered: all copies of
the application see the same database, and if none is ready, nobody answers at all.

The answer has the names of the checks and whether they are fine, not why: that is in the log. They are done at most once a
second.

In Kubernetes, ask more often than the notice lasts:

```yaml
readinessProbe:
  httpGet: { path: /readyz, port: 8080 }
  periodSeconds: 2
  failureThreshold: 1
livenessProbe:
  httpGet: { path: /livez, port: 8080 }
terminationGracePeriodSeconds: 90 # of the pod
```

If nothing is in front of the application, set the notice to zero, as the example does.

## What has no end

News that are sent as they come, and requests that wait for a person, would go on until they are cut off. A handler that
takes a `Stopping` hears when the server takes no more requests:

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

The server waits for whoever holds one, also for a task that a handler has started. So it can be used to let such a task
finish its work, and must not be put away somewhere.

Do not use `until` for events that have an end, such as those of a [workflow that hands out a stream](/guides/streams/):
an execution whose reader is gone is cancelled, and what it did is undone. If these take longer than 30 seconds, set
`finish_within` instead.

## A limit for the time

`.policy(TimeLimit(Duration::from_secs(10)))` on a group answers with a 503 if a handler takes longer. The handler is
dropped where it waits, as it is when the client goes away. An execution that it has started goes on.

## HTTPS and HTTP/2

Most applications have a proxy in front that does this. Without one:

- With the feature `tls`, `server.tls(Tls::files("cert.pem", "key.pem")?)` speaks HTTPS. A renewed certificate is used
  within about a minute, without a restart.
- With the feature `http2`, clients can choose HTTP/2 over HTTPS, or begin with it. A server for gRPC needs that.
