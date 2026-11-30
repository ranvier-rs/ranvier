// Generated from ranvier/docs/CONTRIBUTING.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// ranvier/docs/CONTRIBUTING.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_http::prelude::*;
use http::StatusCode;
async fn _example(ingress: HttpIngress<()>, resources: ()) {
let app = TestApp::new(ingress, resources);
let response = app.send(TestRequest::get("/path")).await.unwrap();
assert_eq!(response.status(), StatusCode::OK);
}
}
