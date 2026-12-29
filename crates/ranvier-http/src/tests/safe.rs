//! Who asks, and from where.

use super::*;
use std::net::IpAddr;

async fn head(endpoint: &Endpoint, method: &str, path: &str, headers: &[(&str, &str)]) -> Response {
    let mut request = http::Request::builder().method(method).uri(path);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    endpoint
        .ask(request.body(Body::from("12345")).unwrap())
        .await
}

#[tokio::test]
async fn htt_020_a_guard_comes_first() {
    struct Signed;
    impl FromRequest<App> for Signed {
        fn describe(contract: &mut Contract) {
            contract.needs([SecurityScheme::bearer(), SecurityScheme::cookie("s")]);
        }
        async fn from_request(request: &mut Request, _: &Arc<App>) -> Result<Self, Response> {
            let is_known = Cookies::of(request).get("s") == Some("ann");
            let refusal = || Problem::new(401, "who?").into_response();
            is_known.then_some(Self).ok_or_else(refusal)
        }
    }
    async fn change(_: Json<Point>) -> NoContent {
        NoContent
    }
    let routes = Routes::new()
        .post("/", change)
        .require::<Signed>()
        .require::<Signed>();
    let contract = &routes.contracts()[0];
    assert_eq!(contract.security.len(), 1);
    let names: Vec<_> = contract.security[0].iter().map(|it| &*it.name).collect();
    assert_eq!(names, ["bearer", "s"]);
    let mut answers = contract.answers.iter();
    assert!(answers.any(|it| it.status == Some(http::StatusCode::UNAUTHORIZED)));
    let endpoint = routes.with_state(Arc::default());
    assert_eq!(head(&endpoint, "POST", "/", &[]).await.status(), 401);
    let known = head(&endpoint, "POST", "/", &[("cookie", "s=ann")]).await;
    assert_eq!(known.status(), 415);
}

#[tokio::test]
async fn htt_021_cookies() {
    async fn show(cookies: Cookies) -> String {
        let all = ["a", "b", "c", "d"].map(|name| cookies.get(name).unwrap_or("-").to_owned());
        format!("{} {cookies:?}", all.join(" "))
    }
    let endpoint = Endpoint::from(Routes::new().get("/", show));
    let headers = [
        ("cookie", "a=1; b=%FF; nothing; c=x%3By; a=2"),
        ("cookie", "d=4;c=5"),
    ];
    let mut answer = head(&endpoint, "GET", "/", &headers).await;
    let text = answer.body_mut().read(100).await.unwrap();
    assert_eq!(text, r#"1 - x;y 4 {"a", "c", "d"}"#);

    let set = |cookie: Cookie| {
        let answer = (cookie, NoContent).into_response();
        answer.headers()["set-cookie"].to_str().unwrap().to_owned()
    };
    let careful = "HttpOnly; SameSite=Lax; Secure; Path=/";
    assert_eq!(set(Cookie::new("a", "1")), format!("a=1; {careful}"));
    let bad = Cookie::new("a", "1; Domain=evil.example\r\nx: y");
    let written = "a=1%3B%20Domain%3Devil.example%0D%0Ax%3A%20y";
    assert_eq!(set(bad), format!("{written}; {careful}"));
    let open = Cookie::new("a", "1").strict().for_scripts().without_https();
    assert_eq!(set(open), "a=1; SameSite=Strict; Path=/");
    assert_eq!(set(Cookie::gone("a")), format!("a=; {careful}; Max-Age=0"));
    assert_eq!(format!("{:?}", Cookie::new("a", "secret")), "Cookie(\"a\")");

    let two = (Cookie::new("a", "1"), (Cookie::new("b", "2"), Json(3)));
    let two = two.into_response();
    assert_eq!(two.headers().get_all("set-cookie").iter().count(), 2);
    assert_eq!(two.status(), 200);
    type Both = Result<(Cookie, NoContent), Problem>;
    let mut contract = Contract::default();
    Both::describe(&mut contract);
    let counts: Vec<_> = contract.answers.iter().map(|it| it.headers.len()).collect();
    assert_eq!(counts, [1, 0]);
}

#[tokio::test]
async fn htt_022_what_another_site_sends() {
    let policy = OwnSite::only().and("https://app.example.com");
    let routes = Routes::<()>::new()
        .get("/", hello)
        .post("/", async || "done")
        .any("/any", async || "done")
        .policy(policy);
    let refuses = |contract: &Contract| {
        let mut answers = contract.answers.iter();
        answers.any(|it| it.status == Some(http::StatusCode::FORBIDDEN))
    };
    let refuses: Vec<_> = routes.contracts().iter().map(refuses).collect();
    assert_eq!(refuses, [false, true, true]);
    let endpoint = Endpoint::from(routes);
    let site = "sec-fetch-site";
    let here = ("host", "example.com");
    for (method, headers, status) in [
        ("POST", vec![], 200),
        ("POST", vec![(site, "same-origin")], 200),
        ("POST", vec![(site, "none")], 200),
        ("POST", vec![(site, "cross-site")], 403),
        ("POST", vec![(site, "same-site")], 403),
        ("GET", vec![(site, "cross-site")], 200),
        (
            "POST",
            vec![(site, "cross-site"), ("origin", "https://app.example.com")],
            200,
        ),
        (
            "POST",
            vec![
                (site, "cross-site"),
                ("origin", "https://example.com"),
                here,
            ],
            403,
        ),
        ("POST", vec![("origin", "https://example.com"), here], 200),
        ("POST", vec![("origin", "https://other.com"), here], 403),
        ("POST", vec![("origin", "null"), here], 403),
    ] {
        let mut answer = head(&endpoint, method, "/", &headers).await;
        assert_eq!(answer.status(), status, "{method} {headers:?}");
        if status == 403 {
            assert_eq!(answer.headers()["content-type"], "application/problem+json");
            let body = answer.body_mut().read(1000).await.unwrap();
            assert!(String::from_utf8_lossy(&body).contains("from another site"));
        }
    }
    for wrong in ["example.com", "https://example.com/a", "ftp://example.com"] {
        let why = panics(|| OwnSite::only().and(wrong));
        assert!(why.contains("is no site"), "{why}");
    }
}

#[tokio::test]
async fn htt_023_headers_for_browsers() {
    async fn own() -> (http::HeaderMap, &'static str) {
        let name = http::header::X_FRAME_OPTIONS;
        let own = [(name, http::HeaderValue::from_static("SAMEORIGIN"))];
        (own.into_iter().collect(), "own")
    }
    let headers = SafeHeaders::new()
        .https_only()
        .with(http::header::REFERRER_POLICY, "no-referrer");
    let endpoint = Endpoint::from(
        Routes::new()
            .get("/", hello)
            .get("/own", own)
            .policy(headers),
    );
    for (path, frame) in [("/", "DENY"), ("/own", "SAMEORIGIN"), ("/none", "DENY")] {
        let answer = head(&endpoint, "GET", path, &[]).await;
        let header = |name: &str| answer.headers()[name].to_str().unwrap().to_owned();
        assert_eq!(header("x-frame-options"), frame, "{path}");
        assert_eq!(header("x-content-type-options"), "nosniff");
        assert_eq!(header("referrer-policy"), "no-referrer");
        assert_eq!(header("strict-transport-security"), "max-age=31536000");
        assert!(header("content-security-policy").contains("default-src 'self';"));
        assert_eq!(
            answer.headers().get_all("x-frame-options").iter().count(),
            1
        );
    }
    let plain = Endpoint::from(Routes::new().get("/", hello).policy(SafeHeaders::default()));
    let answer = head(&plain, "GET", "/", &[]).await;
    assert!(!answer.headers().contains_key("strict-transport-security"));
    let name = http::header::REFERRER_POLICY;
    assert!(panics(|| SafeHeaders::new().with(name, "a\nb")).contains("in a header"));
}

#[tokio::test]
async fn htt_024_where_a_request_comes_from() {
    let proxies = Proxies::read(["10.0.0.0/8", "2001:db8::1", "192.168.1.1"]).unwrap();
    let from = async |peer: &str, lines: &[&str]| {
        let mut request = http::Request::get("/");
        for line in lines {
            request = request.header("x-forwarded-for", *line);
        }
        let peer = Peer {
            address: peer.parse().unwrap(),
            proxies: proxies.clone(),
            stopping: Stopping::default(),
        };
        let mut request = request
            .extension(Arc::new(peer))
            .body(Body::empty())
            .unwrap();
        let ClientIp(address) = ClientIp::take(&mut request, &Arc::new(())).await.unwrap();
        address.to_string()
    };
    for (peer, lines, client) in [
        ("1.1.1.1", &[][..], "1.1.1.1"),
        ("1.1.1.1", &["2.2.2.2"], "1.1.1.1"),
        ("10.0.0.1", &[], "10.0.0.1"),
        ("10.0.0.1", &["2.2.2.2"], "2.2.2.2"),
        (
            "10.0.0.1",
            &["9.9.9.9, 2.2.2.2, 10.0.0.7,192.168.1.1"],
            "2.2.2.2",
        ),
        ("10.0.0.1", &["9.9.9.9", "2.2.2.2"], "2.2.2.2"),
        ("10.0.0.1", &["2.2.2.2, unknown, 10.0.0.7"], "10.0.0.7"),
        ("10.0.0.1", &["10.0.0.3, 10.0.0.2"], "10.0.0.3"),
        ("10.0.0.1", &["2.2.2.2:80"], "2.2.2.2"),
        ("10.0.0.1", &["[2001:db8::2]:80"], "2001:db8::2"),
        ("10.0.0.1", &["[2001:db8::2], 2001:db8::1"], "2001:db8::2"),
        ("::ffff:10.0.0.1", &["::ffff:2.2.2.2"], "2.2.2.2"),
    ] {
        assert_eq!(from(peer, lines).await, client, "{peer} {lines:?}");
    }
    // A proxy appends to a line in which the client has written what is no text.
    for (line, client) in [
        (&b"\xff, 9.9.9.9, \xff, 2.2.2.2"[..], "2.2.2.2"),
        (b"9.9.9.9, \xff", "10.0.0.1"),
    ] {
        let line = http::HeaderValue::from_bytes(line).unwrap();
        let peer = Peer {
            address: [10, 0, 0, 1].into(),
            proxies: proxies.clone(),
            stopping: Stopping::default(),
        };
        let request = http::Request::get("/").header("x-forwarded-for", line);
        let mut request = request
            .extension(Arc::new(peer))
            .body(Body::empty())
            .unwrap();
        let ClientIp(address) = ClientIp::take(&mut request, &Arc::new(())).await.unwrap();
        assert_eq!(address.to_string(), client);
    }
    let why = Proxies::read(["10.0.0.0/99"]).unwrap_err().to_string();
    assert!(why.contains("\"10.0.0.0/99\" is neither"), "{why}");
}

#[tokio::test]
async fn htt_024_the_server_knows_it() {
    async fn show(ClientIp(address): ClientIp) -> String {
        address.to_string()
    }
    let endpoint = Endpoint::from(Routes::new().get("/", show));
    assert_eq!(answer(&endpoint, "GET", "/").await.status(), 500);
    let known: IpAddr = [1, 2, 3, 4].into();
    let request = http::Request::get("/").extension(ClientIp(known));
    let mut answer = endpoint.ask(request.body(Body::empty()).unwrap()).await;
    assert_eq!(answer.body_mut().read(100).await.unwrap(), "1.2.3.4");

    for (proxies, expected) in [(vec![], "127.0.0.1"), (vec!["127.0.0.0/8"], "2.2.2.2")] {
        let server = Server::bind(([127, 0, 0, 1], 0), endpoint.clone()).unwrap();
        let server = server.trust_proxies(proxies).unwrap();
        let address = server.address();
        let stop = Arc::new(Notify::new());
        let stopped = stop.clone();
        let running = tokio::spawn(server.run(async move { stopped.notified().await }));
        let answer = ask(address, "GET /", "x-forwarded-for: 2.2.2.2\r\n", "").await;
        assert!(answer.ends_with(&format!("\r\n\r\n{expected}")), "{answer}");
        stop.notify_one();
        running.await.unwrap().unwrap();
    }
}

#[tokio::test]
async fn htt_025_the_limit_of_a_group() {
    async fn all(bytes: bytes::Bytes) -> String {
        bytes.len().to_string()
    }
    async fn parts(mut body: Body) -> Result<String, BodyError> {
        Ok(body.read(100).await?.len().to_string())
    }
    let group = || {
        Routes::<()>::new()
            .post("/", all)
            .post("/parts", parts)
            .get("/", hello)
    };
    let routes = Routes::new()
        .nest("/outer", group())
        .nest("/inner", group().policy(BodyLimit(5)))
        .policy(BodyLimit(4));
    let limits = |contract: &Contract| {
        let mut answers = contract.answers.iter();
        answers.any(|it| it.status == Some(http::StatusCode::PAYLOAD_TOO_LARGE))
    };
    let limits: Vec<_> = routes.contracts().iter().map(limits).collect();
    assert_eq!(limits, [true, true, false, true, true, false]);
    let endpoint = Endpoint::from(routes);
    for (path, status) in [
        ("/outer", 413),
        ("/outer/parts", 413),
        ("/inner", 200),
        ("/inner/parts", 200),
    ] {
        let answer = head(&endpoint, "POST", path, &[]).await;
        assert_eq!(answer.status(), status, "{path}");
    }
}

#[test]
fn htt_020_who_asks_is_an_argument_before_the_body() {
    async fn right(_: super::User, _: Json<u32>, _: super::User) -> NoContent {
        NoContent
    }
    async fn wrong(_: Json<u32>, _: super::User) -> NoContent {
        NoContent
    }
    async fn nobody(_: Json<u32>, _: State<App>) -> NoContent {
        NoContent
    }
    _ = Routes::new().post("/", right).post("/nobody", nobody);
    let why = panics(|| Routes::new().post("/a", wrong));
    assert!(why.contains("for /a have who asks after the body"), "{why}");
    // A guard around them has asked before.
    _ = Routes::new().post("/", nobody).require::<super::User>();
}
