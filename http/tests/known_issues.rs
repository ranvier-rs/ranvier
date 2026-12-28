//! The request forgery entry of `docs/KNOWN_ISSUES.md`: what happens without
//! the layer, and what the layer on that page refuses. The page shows the
//! module `forgery` as it stands here.

use forgery::refuse_forged_requests;
use http::StatusCode;
use ranvier_core::{Bus, Outcome, Transition};
use ranvier_http::prelude::*;
use ranvier_http::{TestApp, TestRequest};
use ranvier_runtime::Axon;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tower_http::validate_request::ValidateRequestHeaderLayer;

mod forgery {
    use http::{Method, Request, Response, StatusCode, header};
    use http_body::Body as _;
    use ranvier_http::Body;

    /// The origins whose pages may change state, your own site included.
    const ALLOWED_ORIGINS: &[&str] = &["https://app.example.com"];

    pub fn refuse_forged_requests(request: &mut Request<Body>) -> Result<(), Response<Body>> {
        // A `GET` route must not change anything: this check does not cover it.
        if [Method::GET, Method::HEAD, Method::OPTIONS].contains(request.method()) {
            return Ok(());
        }
        let headers = request.headers();
        // Browsers name the page a request comes from; other clients send no `Origin`.
        let origin_allowed = headers
            .get_all(header::ORIGIN)
            .iter()
            .all(|origin| ALLOWED_ORIGINS.iter().any(|allowed| origin == allowed));
        // A page of another site cannot send this type without asking first (CORS preflight).
        let is_json = headers
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(';').next())
            .is_some_and(|value| value.trim().eq_ignore_ascii_case("application/json"));

        let status = if !origin_allowed {
            StatusCode::FORBIDDEN
        } else if !is_json && !request.body().is_end_stream() {
            StatusCode::UNSUPPORTED_MEDIA_TYPE
        } else {
            return Ok(());
        };
        let mut refusal = Response::new(Body::empty());
        *refusal.status_mut() = status;
        Err(refusal)
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Transfer {
    amount: u32,
}

#[derive(Clone)]
struct Pay(Arc<AtomicUsize>);

#[async_trait::async_trait]
impl Transition<Transfer, String> for Pay {
    type Error = String;
    type Resources = ();
    async fn run(&self, transfer: Transfer, _: &(), _: &mut Bus) -> Outcome<String, String> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Outcome::next(format!("paid {}", transfer.amount))
    }
}

#[derive(Clone)]
struct LogOut(Arc<AtomicUsize>);

#[async_trait::async_trait]
impl Transition<(), String> for LogOut {
    type Error = String;
    type Resources = ();
    async fn run(&self, _: (), _: &(), _: &mut Bus) -> Outcome<String, String> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Outcome::next("bye".to_string())
    }
}

fn bank(calls: &Arc<AtomicUsize>) -> HttpIngress<()> {
    let pay = Axon::typed::<Transfer, String>("pay").then(Pay(calls.clone()));
    let log_out = || Axon::simple::<String>("log-out").then(LogOut(calls.clone()));
    Ranvier::http::<()>()
        .post_json::<Transfer, _, _>("/transfers", pay)
        .post("/logout", log_out())
        .get("/session", log_out())
}

const TRANSFER: &str = r#"{"amount":100}"#;
const OWN: &str = "https://app.example.com";

fn transfer(headers: &[(&str, &str)]) -> TestRequest {
    let request = TestRequest::post("/transfers").body(TRANSFER);
    headers.iter().fold(request, |request, (name, value)| {
        request.header(*name, *value)
    })
}

#[tokio::test]
async fn a_form_of_another_site_starts_a_workflow_without_the_layer() {
    let calls = Arc::new(AtomicUsize::new(0));
    let app = TestApp::new(bank(&calls), ());
    let forged = transfer(&[
        ("origin", "https://evil.example"),
        ("content-type", "text/plain"),
    ]);
    assert_eq!(app.send(forged).await.unwrap().status(), StatusCode::OK);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn the_layer_refuses_forged_requests_and_lets_the_others_through() {
    let calls = Arc::new(AtomicUsize::new(0));
    let app = TestApp::new(
        bank(&calls).layer(ValidateRequestHeaderLayer::custom(refuse_forged_requests)),
        (),
    );
    let json = ("content-type", "application/json");

    for (request, status) in [
        // What a page of another site can send without a preflight.
        (
            transfer(&[
                ("origin", "https://evil.example"),
                ("content-type", "text/plain"),
            ]),
            403,
        ),
        (transfer(&[("origin", "https://evil.example")]), 403),
        (transfer(&[("origin", "null"), json]), 403),
        // Another subdomain is the same site, so `SameSite` cookies are sent.
        (
            transfer(&[("origin", "https://blog.example.com"), json]),
            403,
        ),
        // Close to the allowed origin, and not it.
        (transfer(&[("origin", "http://app.example.com"), json]), 403),
        (
            transfer(&[("origin", "https://app.example.com.evil.example"), json]),
            403,
        ),
        // No body, but it changes something.
        (
            TestRequest::post("/logout").header("origin", "https://evil.example"),
            403,
        ),
        // No `Origin`: the content type decides.
        (transfer(&[("content-type", "text/plain")]), 415),
        (
            transfer(&[("content-type", "application/x-www-form-urlencoded")]),
            415,
        ),
        (
            transfer(&[("content-type", "text/plain; application/json")]),
            415,
        ),
        (transfer(&[]), 415),
        (
            transfer(&[("origin", OWN), ("content-type", "text/plain")]),
            415,
        ),
    ] {
        let case = format!("{request:?}");
        let response = app.send(request).await.unwrap();
        assert_eq!(response.status().as_u16(), status, "{case}");
    }
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    for request in [
        transfer(&[("origin", OWN), json]),
        transfer(&[
            ("origin", OWN),
            ("content-type", "Application/JSON; charset=utf-8"),
        ]),
        transfer(&[json]),
        TestRequest::post("/logout").header("origin", OWN),
        TestRequest::get("/session").header("origin", "https://evil.example"),
    ] {
        let case = format!("{request:?}");
        let response = app.send(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{case}");
    }
    assert_eq!(calls.load(Ordering::SeqCst), 5);
}
