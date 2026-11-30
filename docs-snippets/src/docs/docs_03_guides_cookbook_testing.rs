// Generated from docs/03_guides/cookbook/testing.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/cookbook/testing.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;

#[transition]
async fn greet(name: String) -> Outcome<String, String> {
    if name.is_empty() {
        return Outcome::Fault("Name cannot be empty".to_string());
    }
    Outcome::Next(format!("Hello, {}!", name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test] #[ignore = "docs-snippets: compile-only"]
    async fn greet_success() {
        let mut bus = Bus::new();
        let result = greet.run("Alice".to_string(), &(), &mut bus).await;
        assert!(matches!(result, Outcome::Next(ref g) if g == "Hello, Alice!"));
    }

    #[tokio::test] #[ignore = "docs-snippets: compile-only"]
    async fn greet_empty_name() {
        let mut bus = Bus::new();
        let result = greet.run(String::new(), &(), &mut bus).await;
        assert!(matches!(result, Outcome::Fault(ref msg) if msg == "Name cannot be empty"));
    }
}
}

// docs/03_guides/cookbook/testing.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;

#[transition]
async fn parse_quantity(raw: String) -> Outcome<u32, String> {
    match raw.trim().parse::<u32>() {
        Ok(0) => Outcome::Fault("quantity must be positive".to_string()),
        Ok(n) => Outcome::Next(n),
        Err(_) => Outcome::Fault(format!("not a number: {raw}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ranvier_test::{assert_outcome_err, assert_outcome_ok};

    #[tokio::test] #[ignore = "docs-snippets: compile-only"]
    async fn parses_and_rejects() {
        let mut bus = Bus::new();
        assert_outcome_ok!(parse_quantity.run("3".into(), &(), &mut bus).await, |n| {
            assert_eq!(n, 3)
        });
        assert_outcome_err!(parse_quantity.run("0".into(), &(), &mut bus).await, |e| {
            assert_eq!(e, "quantity must be positive")
        });
        assert_outcome_err!(parse_quantity.run("x".into(), &(), &mut bus).await);
    }
}
}

// docs/03_guides/cookbook/testing.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;

pub trait UserDirectory: Send + Sync {
    fn find_user(&self, id: u64) -> Option<String>;
}

#[derive(Clone)]
pub struct AppResources {
    pub users: Arc<dyn UserDirectory>,
}

#[transition]
async fn get_user(user_id: u64, res: &AppResources) -> Outcome<String, String> {
    match res.users.find_user(user_id) {
        Some(name) => Outcome::Next(name),
        None => Outcome::Fault(format!("User {} not found", user_id)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct InMemoryUsers(HashMap<u64, String>);

    impl UserDirectory for InMemoryUsers {
        fn find_user(&self, id: u64) -> Option<String> {
            self.0.get(&id).cloned()
        }
    }

    fn resources() -> AppResources {
        let users = HashMap::from([(1, "Alice".to_string()), (2, "Bob".to_string())]);
        AppResources {
            users: Arc::new(InMemoryUsers(users)),
        }
    }

    #[tokio::test] #[ignore = "docs-snippets: compile-only"]
    async fn found() {
        let result = get_user.run(1, &resources(), &mut Bus::new()).await;
        assert!(matches!(result, Outcome::Next(ref name) if name == "Alice"));
    }

    #[tokio::test] #[ignore = "docs-snippets: compile-only"]
    async fn not_found() {
        let result = get_user.run(999, &resources(), &mut Bus::new()).await;
        assert!(matches!(result, Outcome::Fault(_)));
    }
}
}

// docs/03_guides/cookbook/testing.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;

#[derive(Clone, Debug, PartialEq)]
pub struct TenantId(pub String);

#[transition]
async fn scoped_key(key: String, bus: &mut Bus) -> Outcome<String, String> {
    match bus.get_cloned::<TenantId>() {
        Ok(TenantId(tenant)) => Outcome::Next(format!("{tenant}:{key}")),
        Err(_) => Outcome::Fault("tenant missing".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ranvier_test::TestBus;

    #[tokio::test] #[ignore = "docs-snippets: compile-only"]
    async fn uses_tenant_from_bus() {
        let mut bus = TestBus::new().with(TenantId("acme".into())).build();
        let result = scoped_key.run("orders".into(), &(), &mut bus).await;
        assert!(matches!(result, Outcome::Next(ref k) if k == "acme:orders"));
    }

    #[tokio::test] #[ignore = "docs-snippets: compile-only"]
    async fn faults_without_tenant() {
        let result = scoped_key.run("orders".into(), &(), &mut Bus::new()).await;
        assert!(matches!(result, Outcome::Fault(_)));
    }
}
}

// docs/03_guides/cookbook/testing.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum OrderStatus {
    Pending,
    Processing,
    Shipped,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Order {
    pub id: u64,
    pub status: OrderStatus,
}

#[transition]
async fn process_order(mut order: Order) -> Outcome<Order, String> {
    if order.status != OrderStatus::Pending {
        return Outcome::Fault("Order must be pending".to_string());
    }
    order.status = OrderStatus::Processing;
    Outcome::Next(order)
}

#[transition]
async fn ship_order(mut order: Order) -> Outcome<Order, String> {
    if order.status != OrderStatus::Processing {
        return Outcome::Fault("Order must be processing".to_string());
    }
    order.status = OrderStatus::Shipped;
    Outcome::Next(order)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test] #[ignore = "docs-snippets: compile-only"]
    async fn pending_to_shipped() {
        let mut bus = Bus::new();
        let order = Order { id: 1, status: OrderStatus::Pending };

        let Outcome::Next(processed) = process_order.run(order, &(), &mut bus).await else {
            panic!("expected processing to succeed");
        };
        assert_eq!(processed.status, OrderStatus::Processing);

        let Outcome::Next(shipped) = ship_order.run(processed, &(), &mut bus).await else {
            panic!("expected shipping to succeed");
        };
        assert_eq!(shipped.status, OrderStatus::Shipped);
    }

    #[tokio::test] #[ignore = "docs-snippets: compile-only"]
    async fn cannot_ship_pending_order() {
        let order = Order { id: 1, status: OrderStatus::Pending };
        let result = ship_order.run(order, &(), &mut Bus::new()).await;
        assert!(matches!(result, Outcome::Fault(_)));
    }
}
}

// docs/03_guides/cookbook/testing.md block 06
#[rustfmt::skip]
mod b06 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;

#[transition]
async fn validate_input(input: String) -> Outcome<String, String> {
    if input.len() < 3 {
        return Outcome::Fault("Input too short".to_string());
    }
    Outcome::Next(input.to_uppercase())
}

#[transition]
async fn process_data(data: String) -> Outcome<String, String> {
    Outcome::Next(format!("PROCESSED: {}", data))
}

#[transition]
async fn finalize(data: String) -> Outcome<String, String> {
    Outcome::Next(format!("{} [DONE]", data))
}

pub fn pipeline() -> Axon<String, String, String> {
    Axon::<String, String, String>::new("pipeline")
        .then(validate_input)
        .then(process_data)
        .then(finalize)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ranvier_test::{TestAxon, TestBus, assert_outcome_err, assert_outcome_ok};

    /// 저장소 없이 실행한 결과를 꺼낸다. 다른 variant는 테스트 실패로 본다.
    fn unpersisted<T>(report: ExecutionReport<T>) -> T {
        match report {
            ExecutionReport::Unpersisted { result, .. } => result,
            _ => panic!("expected an execution without persistence"),
        }
    }

    #[tokio::test] #[ignore = "docs-snippets: compile-only"]
    async fn full_pipeline() {
        let report = pipeline().execute("hello".to_string(), &(), &mut Bus::new()).await;
        assert_outcome_ok!(unpersisted(report), |out| {
            assert_eq!(out, "PROCESSED: HELLO [DONE]")
        });
    }

    #[tokio::test] #[ignore = "docs-snippets: compile-only"]
    async fn stops_at_first_fault() {
        let (report, _bus) = TestAxon::run(pipeline(), "hi".to_string(), &(), TestBus::new()).await;
        assert_outcome_err!(unpersisted(report), |e| assert_eq!(e, "Input too short"));
    }
}
}

// docs/03_guides/cookbook/testing.md block 07
#[rustfmt::skip]
mod b07 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;

#[transition]
async fn step_one(input: String) -> Outcome<String, String> {
    Outcome::Next(format!("{}-step1", input))
}

#[transition]
async fn step_two(input: String) -> Outcome<String, String> {
    Outcome::Next(format!("{}-step2", input))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ranvier::core::schematic::NodeKind;

    #[test] #[ignore = "docs-snippets: compile-only"]
    fn nodes_follow_builder_order() {
        let axon = Axon::<String, String, String>::new("two_steps")
            .then(step_one)
            .then(step_two);

        let atoms: Vec<&str> = axon
            .schematic
            .nodes
            .iter()
            .filter(|node| matches!(node.kind, NodeKind::Atom))
            .map(|node| node.label.as_str())
            .collect();
        assert_eq!(atoms, ["step_one", "step_two"]);
    }
}
}

// docs/03_guides/cookbook/testing.md block 08
#[rustfmt::skip]
mod b08 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Request {
    pub user_type: String,
    pub data: String,
}

#[transition]
async fn require_premium(req: Request) -> Outcome<Request, String> {
    match req.user_type.as_str() {
        "premium" | "admin" => Outcome::Next(req),
        _ => Outcome::Fault("Access denied".to_string()),
    }
}

#[transition]
async fn premium_processing(req: Request) -> Outcome<String, String> {
    Outcome::Next(format!("Premium: {}", req.data))
}

pub fn premium_flow() -> Axon<Request, String, String> {
    Axon::<Request, Request, String>::new("premium_flow")
        .then(require_premium)
        .then(premium_processing)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn run(user_type: &str) -> Outcome<String, String> {
        let request = Request {
            user_type: user_type.to_string(),
            data: "important data".to_string(),
        };
        match premium_flow().execute(request, &(), &mut Bus::new()).await {
            ExecutionReport::Unpersisted { result, .. } => result,
            _ => panic!("expected an execution without persistence"),
        }
    }

    #[tokio::test] #[ignore = "docs-snippets: compile-only"]
    async fn premium_user_passes() {
        assert!(matches!(run("premium").await, Outcome::Next(ref s) if s == "Premium: important data"));
    }

    #[tokio::test] #[ignore = "docs-snippets: compile-only"]
    async fn regular_user_is_rejected() {
        assert!(matches!(run("regular").await, Outcome::Fault(ref e) if e == "Access denied"));
    }
}
}

// docs/03_guides/cookbook/testing.md block 09
#[rustfmt::skip]
mod b09 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CreateUserRequest {
    pub name: String,
    pub email: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserResponse {
    pub id: u64,
    pub name: String,
    pub email: String,
}

#[transition]
async fn health() -> Outcome<String, String> {
    Outcome::Next("ok".to_string())
}

#[transition]
async fn create_user(req: CreateUserRequest) -> Outcome<UserResponse, String> {
    Outcome::Next(UserResponse { id: 1, name: req.name, email: req.email })
}

pub fn app() -> HttpIngress<()> {
    Ranvier::http::<()>()
        .get("/health", Axon::<(), (), String>::new("health").then(health))
        .post_typed_json_out::<CreateUserRequest, _, _>(
            "/users",
            Axon::<CreateUserRequest, CreateUserRequest, String>::new("create_user")
                .then(create_user),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test] #[ignore = "docs-snippets: compile-only"]
    async fn health_endpoint() {
        let app = TestApp::new(app(), ());
        let response = app.send(TestRequest::get("/health")).await.unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.text().unwrap(), "ok");
    }

    #[tokio::test] #[ignore = "docs-snippets: compile-only"]
    async fn create_user_returns_json() {
        let app = TestApp::new(app(), ());
        let body = CreateUserRequest {
            name: "Alice".to_string(),
            email: "alice@example.com".to_string(),
        };
        let response = app
            .send(TestRequest::post("/users").json(&body).unwrap())
            .await
            .unwrap();

        assert_eq!(response.status(), 200);
        let user: UserResponse = response.json().unwrap();
        assert_eq!(user.name, "Alice");
        assert_eq!(user.email, "alice@example.com");
    }

    #[tokio::test] #[ignore = "docs-snippets: compile-only"]
    async fn malformed_body_is_rejected_before_the_circuit() {
        let app = TestApp::new(app(), ());
        let response = app
            .send(
                TestRequest::post("/users")
                    .header("content-type", "application/json")
                    .text("{\"name\":"),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), 400);
    }
}
}

// docs/03_guides/cookbook/testing.md block 10
#[rustfmt::skip]
mod b10 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;

#[transition]
async fn protected_resource() -> Outcome<String, String> {
    Outcome::Next("Secret data".to_string())
}

pub fn protected_app() -> HttpIngress<()> {
    Ranvier::http::<()>()
        .guard(AuthGuard::<()>::api_key("X-API-Key", vec!["valid_key".to_string()]))
        .get(
            "/protected",
            Axon::<(), (), String>::new("protected").then(protected_resource),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test] #[ignore = "docs-snippets: compile-only"]
    async fn valid_key_passes() {
        let app = TestApp::new(protected_app(), ());
        let response = app
            .send(TestRequest::get("/protected").header("X-API-Key", "valid_key"))
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.text().unwrap(), "Secret data");
    }

    #[tokio::test] #[ignore = "docs-snippets: compile-only"]
    async fn missing_or_invalid_key_is_rejected() {
        let app = TestApp::new(protected_app(), ());
        for request in [
            TestRequest::get("/protected"),
            TestRequest::get("/protected").header("X-API-Key", "invalid_key"),
        ] {
            let response = app.send(request).await.unwrap();
            assert_eq!(response.status(), 401);
        }
    }
}
}

// docs/03_guides/cookbook/testing.md block 11
#[rustfmt::skip]
mod b11 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use http::StatusCode;
use ranvier::prelude::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
pub struct ItemStore {
    items: Arc<Mutex<HashMap<u64, String>>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct NewItem {
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum ItemError {
    BadId,
    NotFound,
}

#[transition]
async fn create_item(item: NewItem, store: &ItemStore) -> Outcome<u64, ItemError> {
    let mut items = store.items.lock().unwrap();
    let id = items.len() as u64 + 1;
    items.insert(id, item.name);
    Outcome::Next(id)
}

#[transition]
async fn get_item(_input: (), store: &ItemStore, bus: &mut Bus) -> Outcome<String, ItemError> {
    let Ok(id) = bus.path_param::<u64>("id") else {
        return Outcome::Fault(ItemError::BadId);
    };
    match store.items.lock().unwrap().get(&id) {
        Some(name) => Outcome::Next(name.clone()),
        None => Outcome::Fault(ItemError::NotFound),
    }
}

fn item_error(error: &ItemError) -> HttpResponse {
    match error {
        ItemError::BadId => (StatusCode::BAD_REQUEST, "bad id").into_response(),
        ItemError::NotFound => (StatusCode::NOT_FOUND, "not found").into_response(),
    }
}

pub fn item_app() -> HttpIngress<ItemStore> {
    Ranvier::http::<ItemStore>()
        .bus_injector(|parts, bus| {
            if let Some(params) = parts.extensions.get::<PathParams>() {
                bus.insert(params.clone());
            }
        })
        .post_typed_json_out::<NewItem, _, _>(
            "/items",
            Axon::<NewItem, NewItem, ItemError, ItemStore>::new("create_item").then(create_item),
        )
        .get_with_error(
            "/items/:id",
            Axon::<(), (), ItemError, ItemStore>::new("get_item").then(get_item),
            item_error,
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test] #[ignore = "docs-snippets: compile-only"]
    async fn create_then_read() {
        let app = TestApp::new(item_app(), ItemStore::default());

        let response = app
            .send(TestRequest::post("/items").json(&NewItem { name: "Test Item".into() }).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let id: u64 = response.json().unwrap();
        assert_eq!(id, 1);

        let response = app.send(TestRequest::get(format!("/items/{id}"))).await.unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.text().unwrap(), "Test Item");

        let response = app.send(TestRequest::get("/items/999")).await.unwrap();
        assert_eq!(response.status(), 404);

        let response = app.send(TestRequest::get("/items/abc")).await.unwrap();
        assert_eq!(response.status(), 400);
    }
}
}

// docs/03_guides/cookbook/testing.md block 12
#[rustfmt::skip]
mod b12 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Clone, Default)]
pub struct Counters {
    pub calls: Arc<AtomicUsize>,
}

#[derive(Clone, Debug)]
pub struct RequestId(pub String);

#[transition]
async fn count_call(input: u32, res: &Counters, bus: &mut Bus) -> Outcome<String, String> {
    res.calls.fetch_add(1, Ordering::SeqCst);
    let request_id = bus.get_cloned::<RequestId>().map(|r| r.0).unwrap_or_default();
    Outcome::Next(format!("{request_id}:{input}"))
}

#[cfg(test)]
mod fixtures {
    use super::*;
    use ranvier_test::TestBus;

    pub fn counters() -> Counters {
        Counters::default()
    }

    pub fn bus_with_request_id() -> Bus {
        TestBus::new().with(RequestId("req-1".into())).build()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fixtures::*;

    #[tokio::test] #[ignore = "docs-snippets: compile-only"]
    async fn counts_each_call() {
        let res = counters();
        let mut bus = bus_with_request_id();
        let result = count_call.run(7, &res, &mut bus).await;
        assert!(matches!(result, Outcome::Next(ref s) if s == "req-1:7"));
        assert_eq!(res.calls.load(Ordering::SeqCst), 1);
    }
}
}

// docs/03_guides/cookbook/testing.md block 13
#[rustfmt::skip]
mod b13 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use std::time::Duration;

#[transition]
async fn slow_step(input: u32) -> Outcome<u32, String> {
    tokio::time::sleep(Duration::from_millis(10)).await;
    Outcome::Next(input + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test] #[ignore = "docs-snippets: compile-only"]
    async fn finishes_within_deadline() {
        let result = tokio::time::timeout(
            Duration::from_secs(5),
            slow_step.run(1, &(), &mut Bus::new()),
        )
        .await
        .expect("transition timed out");
        assert!(matches!(result, Outcome::Next(2)));
    }
}
}

// docs/03_guides/cookbook/testing.md block 14
#[rustfmt::skip]
mod b14 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;

#[transition]
async fn validate_name(input: String) -> Outcome<String, String> {
    if input.is_empty() {
        return Outcome::Fault("empty".into());
    }
    if input.len() > 64 {
        return Outcome::Fault("too long".into());
    }
    if !input.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Outcome::Fault("invalid characters".into());
    }
    Outcome::Next(input)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test] #[ignore = "docs-snippets: compile-only"]
    async fn rejects_each_invalid_shape() {
        let cases = [
            (String::new(), "empty"),
            ("a".repeat(65), "too long"),
            ("invalid@@@".to_string(), "invalid characters"),
        ];
        for (input, expected) in cases {
            let result = validate_name.run(input, &(), &mut Bus::new()).await;
            assert!(matches!(result, Outcome::Fault(ref e) if e == expected), "{expected}");
        }
    }
}
}
