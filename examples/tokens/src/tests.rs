use super::*;
use ranvier_http::{Body, http};
use tokio::sync::oneshot;

/// The issuer is on a port of its own, as it will be.
#[tokio::test]
async fn whoever_the_issuer_has_signed_in() {
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = free.local_addr().unwrap();
    drop(free);
    let name = format!("http://{address}");
    let real = Arc::new(issuer::Issuer::new(&name).unwrap());
    let server = Server::bind(address, issuer::routes().with_state(real.clone())).unwrap();
    let (stop, stopped) = oneshot::channel::<()>();
    let server = tokio::spawn(server.run(async { _ = stopped.await }));

    let tokens = tokens(&name).unwrap();
    let api = routes().with_state(Arc::new(App { tokens }));
    let ask = async |what: &str, token: &str| {
        let (method, path) = what.split_once(' ').unwrap();
        let request = http::Request::builder().method(method).uri(path);
        let request = request.header("authorization", format!("Bearer {token}"));
        let mut answer = api.ask(request.body(Body::empty()).unwrap()).await;
        let read = answer.body_mut().read(1000).await.unwrap();
        let read = String::from_utf8(read.to_vec()).unwrap();
        (answer.status().as_u16(), read)
    };
    let ann = real.token("ann", "").unwrap();
    assert_eq!(ask("GET /me", &ann).await, (200, "\"ann\"".to_owned()));
    assert_eq!(ask("DELETE /reports", &ann).await.0, 403);
    let writer = real.token("ann", "reports:read reports:write").unwrap();
    assert_eq!(ask("DELETE /reports", &writer).await.0, 204);

    // Another one with the same name and the same id of its key.
    let false_one = issuer::Issuer::new(&name).unwrap();
    let token = false_one.token("ann", "").unwrap();
    assert_eq!(ask("GET /me", &token).await.0, 401);

    stop.send(()).unwrap();
    server.await.unwrap().unwrap();
}
