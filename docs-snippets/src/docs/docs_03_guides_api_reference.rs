// Generated from docs/03_guides/api_reference.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/api_reference.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]

fn demo() {
use ranvier_core::Bus;

let mut bus = Bus::new();

// 값 삽입
bus.insert(42_i32);
bus.insert("hello".to_string());

// 읽기 (불변 참조)
let num = bus.read::<i32>().unwrap();
assert_eq!(*num, 42);

// 제거
let value = bus.remove::<i32>().unwrap();
assert_eq!(value, 42);
}
}

// docs/03_guides/api_reference.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]

fn demo(error_handler_id: uuid::Uuid) {
use ranvier_core::Outcome;
use serde_json::json;

// 다음 단계로 진행
let success: Outcome<i32, String> = Outcome::Next(42);

// 에러 발생
let error: Outcome<i32, String> = Outcome::Fault("connection failed".into());

// 이름 있는 브랜치로 분기 (payload는 JSON)
let branch: Outcome<i32, String> = Outcome::Branch("validate".into(), Some(json!(100)));

// 특정 노드 ID(Uuid)로 점프
let jump: Outcome<i32, String> = Outcome::Jump(error_handler_id, Some(json!(500)));

// 부수 효과 이벤트 방출 (흐름은 끊지 않음)
let emit: Outcome<i32, String> = Outcome::Emit("order.created".into(), Some(json!({ "status": 200 })));
}
}

// docs/03_guides/api_reference.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::{Outcome, Bus};
use std::sync::Arc;

// 수동 Transition 정의 (일반적으로는 #[transition] 매크로 사용)
async fn validate_input(
    input: i32,
    _resources: &(),
    bus: &mut Bus,
) -> Outcome<String, String> {
    if input > 0 {
        bus.insert(format!("validated_{}", input));
        Outcome::Next(format!("valid: {}", input))
    } else {
        Outcome::Fault("input must be positive".into())
    }
}
}

// docs/03_guides/api_reference.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
async fn demo(axon: Axon<(), (), String>, bus: Bus) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier_core::{Schematic, Timeline};

// Axon을 구성하면 Schematic도 함께 만들어짐
let schematic: &Schematic = axon.schematic();

// 노드 정보 접근
for node in &schematic.nodes {
    println!("Node: {} ({:?})", node.label, node.kind);
}

// JSON으로 내보내기 (VSCode Circuit 뷰, Inspector)
let json = serde_json::to_string_pretty(schematic)?;

// 실행 타임라인 (실행 전에 Bus에 Timeline을 넣어 두면 기록됨)
if let Ok(timeline) = bus.get_cloned::<Timeline>() {
    for event in &timeline.events {
        println!("{:?}", event);
    }
}
Ok(())
}
}

// docs/03_guides/api_reference.md block 06
#[rustfmt::skip]
mod b06 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]

async fn demo() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier_core::config::RanvierConfig;

// ranvier.toml 탐색 + RANVIER_PROFILE 프로파일 + 환경 변수 오버라이드
let config = RanvierConfig::load()?;

// 로깅 초기화 ([logging] 섹션 사용)
config.init_logging();

// 설정 값 접근
let addr = config.bind_addr();           // "host:port"
let port = config.server.port;
let timeout = config.shutdown_timeout(); // Duration

// 프로파일 직접 적용 (예: dev, prod)
let mut prod = RanvierConfig::discover()?;
prod.apply_profile("prod")?;
Ok(())
}
}

// docs/03_guides/api_reference.md block 07
#[rustfmt::skip]
mod b07 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
async fn demo() {
use ranvier::prelude::*;

#[transition]
async fn infallible_operation(input: i32) -> Outcome<i32, Never> {
    // 에러를 반환할 수 없음 — Never는 인스턴스화 불가능
    Outcome::Next(input * 2)
}

// Axon<i32, i32, Never, ()>는 절대 Fault를 반환하지 않음
let axon = Axon::typed::<i32, Never>("safe").then(infallible_operation);

let mut bus = Bus::new();
let report = axon.execute(10, &(), &mut bus).await;
assert!(matches!(report, ExecutionReport::Unpersisted { result: Outcome::Next(20), .. }));
}
}

// docs/03_guides/api_reference.md block 08
#[rustfmt::skip]
mod b08 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;

#[transition]
async fn greet(name: String) -> Outcome<String, String> {
    if name.is_empty() {
        Outcome::Fault("name cannot be empty".into())
    } else {
        Outcome::Next(format!("Hello, {}!", name))
    }
}

// 자동으로 Transition 시그니처 생성:
// async fn greet(name: String, _: &(), bus: &mut Bus) -> Outcome<String, String>
}

// docs/03_guides/api_reference.md block 09
#[rustfmt::skip]
mod b09 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize, schemars::JsonSchema)]
struct LoginRequest {
    username: String,
    password: String,
}

#[derive(Serialize)]
struct LoginResponse {
    token: String,
}

#[transition(schema)]
async fn login(req: LoginRequest) -> Outcome<LoginResponse, String> {
    // 자동으로 Inspector에 JSON Schema 등록
    if req.username == "admin" && req.password == "secret" {
        Outcome::Next(LoginResponse {
            token: "jwt_token_here".into(),
        })
    } else {
        Outcome::Fault("invalid credentials".into())
    }
}
}

// docs/03_guides/api_reference.md block 10
#[rustfmt::skip]
mod b10 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
async fn demo() {
use ranvier::prelude::*;

#[transition]
async fn parse_input(input: String) -> Outcome<i32, String> {
    input.parse::<i32>()
        .map(Outcome::Next)
        .unwrap_or_else(|_| Outcome::Fault("invalid number".into()))
}

#[transition]
async fn double(num: i32) -> Outcome<i32, String> {
    Outcome::Next(num * 2)
}

#[transition]
async fn format_output(num: i32) -> Outcome<String, String> {
    Outcome::Next(format!("Result: {}", num))
}

// Axon 구성
let axon = Axon::new("math_pipeline")
    .then(parse_input)
    .then(double)
    .then(format_output);

// 실행
let mut bus = Bus::new();
let report = axon.execute("21".to_string(), &(), &mut bus).await;
assert!(matches!(
    report,
    ExecutionReport::Unpersisted { result: Outcome::Next(ref out), .. } if out == "Result: 42"
));
}
}

// docs/03_guides/api_reference.md block 11
#[rustfmt::skip]
mod b11 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
fn demo() {
use ranvier_runtime::RetryPolicy;
use std::time::Duration;

// Fixed backoff: 3회 재시도, 각 1초 간격
let fixed = RetryPolicy::fixed(3, Duration::from_secs(1));

// Exponential backoff: 5회 재시도, 100ms부터 시작 (2배씩 증가, 최대 5초)
let exponential = RetryPolicy::exponential(5, Duration::from_millis(100), 2.0, Duration::from_secs(5));

// Axon에 적용
#[transition]
async fn flaky_api_call(url: String) -> Outcome<String, String> {
    // 간헐적으로 실패할 수 있는 API 호출
    Outcome::Next("response".into())
}

let axon = Axon::new("api")
    .then_with_retry(flaky_api_call, RetryPolicy::fixed(3, Duration::from_secs(1)));
}
}

// docs/03_guides/api_reference.md block 12
#[rustfmt::skip]
mod b12 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use std::time::Duration;

#[transition]
async fn hello_handler() -> Outcome<String, String> {
    Outcome::Next("Hello, Ranvier!".into())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    Ranvier::http()
        .bind("127.0.0.1:8080")
        .get("/hello", Axon::new("hello").then(hello_handler))
        .health_endpoint("/health")
        .graceful_shutdown(Duration::from_secs(10))
        .run(())
        .await
}
}

// docs/03_guides/api_reference.md block 13
#[rustfmt::skip]
mod b13 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]

fn demo() {
use ranvier_http::ProblemDetail;

let problem = ProblemDetail {
    type_uri: "https://example.com/errors/not-found".into(),
    title: "Resource Not Found".into(),
    status: 404,
    detail: Some("The requested user ID does not exist".into()),
    instance: Some("/users/12345".into()),
    extensions: Default::default(),
};

// JSON 응답:
// {
//   "type": "https://example.com/errors/not-found",
//   "title": "Resource Not Found",
//   "status": 404,
//   "detail": "The requested user ID does not exist",
//   "instance": "/users/12345"
// }
}
}

// docs/03_guides/api_reference.md block 14
#[rustfmt::skip]
mod b14 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_http::{IntoProblemDetail, ProblemDetail};

#[derive(Debug)]
enum AppError {
    NotFound(String),
    Unauthorized,
    ValidationError(String),
}

impl IntoProblemDetail for AppError {
    fn into_problem_detail(&self) -> ProblemDetail {
        match self {
            AppError::NotFound(id) => ProblemDetail::new(404, "Not Found")
                .with_detail(format!("Resource {} not found", id)),
            AppError::Unauthorized => ProblemDetail::new(401, "Unauthorized"),
            AppError::ValidationError(msg) => ProblemDetail::new(400, "Validation Error")
                .with_detail(msg.clone()),
        }
    }
}
}

// docs/03_guides/api_reference.md block 15
#[rustfmt::skip]
mod b15 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]

async fn demo() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier_http::{Ranvier, WebSocketConnection, WebSocketError};
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
struct ChatMessage {
    user: String,
    text: String,
}

#[derive(Serialize)]
struct ChatResponse {
    timestamp: u64,
    message: String,
}

async fn websocket_handler(mut conn: WebSocketConnection) -> Result<(), WebSocketError> {
    // JSON 메시지 수신
    while let Some(msg) = conn.next_json::<ChatMessage>().await? {
        println!("Received: {} from {}", msg.text, msg.user);

        // JSON 메시지 전송
        conn.send_json(&ChatResponse {
            timestamp: 1234567890,
            message: format!("Echo: {}", msg.text),
        }).await?;
    }

    Ok(())
}

// 라우트 등록: 핸들러는 (연결, 리소스, Bus)를 받음
Ranvier::http::<()>()
    .ws("/chat", |conn, _resources, _bus| async move {
        if let Err(error) = websocket_handler(conn).await {
            tracing::warn!(%error, "websocket session ended with an error");
        }
    })
    .run(())
    .await?;
Ok(())
}
}

// docs/03_guides/api_reference.md block 16
#[rustfmt::skip]
mod b16 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]

async fn demo() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier::prelude::*;

#[transition]
async fn get_user(_input: (), bus: &mut Bus) -> Outcome<String, String> {
    // HTTP 어댑터가 Bus에 넣은 PathParams에서 읽음 (BusHttpExt)
    let user_id: u64 = match bus.path_param("id") {
        Ok(id) => id,
        Err(error) => return Outcome::Fault(error),
    };

    Outcome::Next(format!("User ID: {}", user_id))
}

// 라우트 등록: GET /users/:id
Ranvier::http()
    .get("/users/:id", Axon::simple::<String>("get_user").then(get_user))
    .run(())
    .await?;
Ok(())
}
}

// docs/03_guides/api_reference.md block 17
#[rustfmt::skip]
mod b17 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]

async fn demo() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize, schemars::JsonSchema)]
struct CreateUserRequest {
    username: String,
    email: String,
}

#[derive(Deserialize, Serialize)]
struct CreateUserResponse {
    id: u64,
    username: String,
}

#[transition]
async fn create_user(req: CreateUserRequest) -> Outcome<CreateUserResponse, String> {
    // 유효성 검증
    if req.username.is_empty() {
        return Outcome::Fault("username cannot be empty".into());
    }

    // 사용자 생성 로직
    let response = CreateUserResponse {
        id: 12345,
        username: req.username,
    };

    Outcome::Next(response)
}

// POST /users: JSON 본문 → CreateUserRequest, 결과 → JSON 응답
Ranvier::http()
    .post_typed_json_out(
        "/users",
        Axon::typed::<CreateUserRequest, String>("create_user").then(create_user),
    )
    .run(())
    .await?;
Ok(())
}
}

// docs/03_guides/api_reference.md block 18
#[rustfmt::skip]
mod b18 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
async fn demo() {
use ranvier::prelude::*; // ranvier_std::prelude 포함

#[transition]
async fn process(data: String) -> Outcome<String, String> {
    Outcome::Next(data.to_uppercase())
}

let axon = Axon::typed::<String, String>("pipeline")
    .then(LogNode::new("input", "info"))               // 입력 로깅
    .then(FilterNode::new(|s: &String| !s.is_empty())) // 빈 문자열 거부
    .then(process)
    .then(LogNode::new("output", "info"));             // 출력 로깅

let mut bus = Bus::new();
let report = axon.execute("hello".to_string(), &(), &mut bus).await;
assert!(matches!(
    report,
    ExecutionReport::Unpersisted { result: Outcome::Next(ref out), .. } if out == "HELLO"
));
}
}

// docs/03_guides/api_reference.md block 19
#[rustfmt::skip]
mod b19 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
struct CreatePostRequest;
#[derive(serde::Serialize, serde::Deserialize)]
struct Post;
#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct ApiError;
#[transition]
async fn get_post() -> Outcome<Post, ApiError> {
    todo!()
}
async fn demo() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier::prelude::*;
use ranvier_openapi::OpenApiGenerator;

#[transition(schema)]
async fn create_post(req: CreatePostRequest) -> Outcome<Post, ApiError> {
    // ...
    todo!()
}

let app = Ranvier::http::<()>()
    .post_typed_json_out(
        "/posts",
        Axon::typed::<CreatePostRequest, ApiError>("create_post").then(create_post),
    )
    .get_json_out("/posts/:id", Axon::simple::<ApiError>("get_post").then(get_post));

// OpenAPI 문서 생성 (등록된 라우트에서)
let openapi_spec = OpenApiGenerator::from_ingress(&app)
    .title("Blog API")
    .version("1.0.0")
    .build();

// JSON 출력
println!("{}", serde_json::to_string_pretty(&openapi_spec)?);
Ok(())
}
}

// docs/03_guides/api_reference.md block 20
#[rustfmt::skip]
mod b20 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]

async fn demo() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier::prelude::*;
use ranvier_audit::{AuditChain, AuditEvent, InMemoryAuditSink};

// 해시 체인 감사 로그 (변조 탐지)
let chain = AuditChain::new();
chain
    .append(AuditEvent::new(
        "evt-1".into(),
        "admin".into(),
        "delete_user".into(),
        "user:42".into(),
    ))
    .await;
chain.verify().await?;

// Axon 실행을 감사 sink로 기록 (FileAuditSink, PostgresAuditSink 등)
#[transition]
async fn delete_user(user_id: u64) -> Outcome<(), String> {
    // 삭제 로직
    Outcome::Next(())
}

let axon = Axon::typed::<u64, String>("delete_user")
    .then(delete_user)
    .with_audit_sink(InMemoryAuditSink::new());
Ok(())
}
}

// docs/03_guides/api_reference.md block 21
#[rustfmt::skip]
mod b21 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]

fn demo() {
use ranvier_compliance::{ClassificationLevel, ErasureRequest, FieldNamePiiDetector, Sensitive};

// 민감 데이터 래퍼: Debug 출력과 로그에서 값이 가려짐
let email = Sensitive::with_classification(
    "alice@example.com".to_string(),
    ClassificationLevel::Restricted,
);

// 필드 이름 기반 PII 탐지
let detector = FieldNamePiiDetector::new();
let findings = detector.scan_value(&serde_json::json!({
    "email": "alice@example.com",
    "plan": "pro",
}));

// 삭제 요청 (GDPR right to erasure)
let request = ErasureRequest::new("req-1".into(), "user-42".into(), vec!["profile".into()])
    .with_reason("user request");
}
}

// docs/03_guides/api_reference.md block 22
#[rustfmt::skip]
mod b22 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[transition]
async fn list_users() -> Outcome<String, String> {
    todo!()
}
use ranvier::prelude::*;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    // Inspector 서버 시작 (포트 9090, 개발 모드에서만)
    let user_axon = Axon::simple::<String>("users")
        .then(list_users)
        .serve_inspector(9090);

    // 메인 HTTP 서버
    Ranvier::http()
        .bind("127.0.0.1:8080")
        .get("/api/users", user_axon)
        .run(())
        .await
}
}

// docs/03_guides/api_reference.md block 23
#[rustfmt::skip]
mod b23 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
// 이것만으로 모든 핵심 기능 사용 가능
use ranvier::prelude::*;

#[transition]
async fn my_handler() -> Outcome<String, String> {
    Outcome::Next("hello".to_uppercase())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    Ranvier::http()
        .bind("127.0.0.1:8080")
        .get("/api", Axon::new("handler").then(my_handler))
        .run(())
        .await
}
}
