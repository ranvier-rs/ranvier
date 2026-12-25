//! What a request costs must not grow with the routes registered before its own.

use async_trait::async_trait;
use ranvier_core::prelude::*;
use ranvier_http::{Body, prelude::*};
use ranvier_runtime::Axon;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use tower::ServiceExt as _;

thread_local!(static ALLOCATIONS: Cell<usize> = const { Cell::new(0) });

struct Counting;

// SAFETY: every call is passed to the system allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.with(|count| count.set(count.get() + 1));
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

#[derive(Clone)]
struct Pong;

#[async_trait]
impl Transition<(), String> for Pong {
    type Error = String;
    type Resources = ();
    async fn run(&self, _: (), _: &(), _: &mut Bus) -> Outcome<String, String> {
        Outcome::Next("pong".into())
    }
}

fn pong() -> Axon<(), (), String> {
    Axon::new("pong")
}

/// Allocations of one request to the route registered after `others`.
async fn allocations(others: usize) -> usize {
    let mut ingress = Ranvier::http::<()>();
    for index in 0..others {
        ingress = ingress.get(format!("/orders/{index}/:item"), pong().then(Pong));
    }
    let service = ingress.get("/ping", pong().then(Pong)).into_raw_service(());
    let mut counted = 0;
    // The first request also fills lazily created state.
    for _ in 0..2 {
        let request = http::Request::get("/ping").body(Body::empty()).unwrap();
        let service = service.clone();
        let before = ALLOCATIONS.with(Cell::get);
        let response = service.oneshot(request).await.unwrap();
        counted = ALLOCATIONS.with(Cell::get) - before;
        assert_eq!(response.status(), http::StatusCode::OK);
    }
    counted
}

#[tokio::test]
async fn a_request_allocates_the_same_behind_any_number_of_routes() {
    assert_eq!(allocations(0).await, allocations(200).await);
}
