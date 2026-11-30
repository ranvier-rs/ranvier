// Generated from docs/03_guides/cookbook_llm_pipeline.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/cookbook_llm_pipeline.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use async_trait::async_trait;
use ranvier_core::prelude::*;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum PipelineError { InvalidInput(String), Timeout(String), Provider(String) }
#[derive(Clone, Default)]
pub struct AppResources;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct ChatRequest { pub message: String }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ChatResponse { pub message: String }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Intent { pub required_tools: Vec<String>, pub query: String, pub location: String, pub expression: String }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ToolOutput { pub tool: String, pub value: String }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ToolResults { pub outputs: Vec<ToolOutput> }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct RawResponse { pub text: String }
#[allow(unused_macros)]
macro_rules! stub_impl {
    ($name:ident: $from:ty => $to:ty) => {
        #[async_trait]
        impl Transition<$from, $to> for $name {
            type Error = PipelineError;
            type Resources = AppResources;
            async fn run(&self, _input: $from, _resources: &AppResources, _bus: &mut Bus) -> Outcome<$to, PipelineError> {
                todo!()
            }
        }
    };
}
#[allow(unused_macros)]
macro_rules! stub {
    ($name:ident: $from:ty => $to:ty) => {
        #[derive(Clone)]
        pub struct $name;
        stub_impl!($name: $from => $to);
    };
}
stub!(ClassifyIntent: ChatRequest => Intent);
stub!(ExecuteTools: Intent => ToolResults);
stub!(SynthesizeResponse: ToolResults => RawResponse);
stub!(FormatOutput: RawResponse => ChatResponse);
use ranvier_runtime::Axon;

fn chat_pipeline() -> Axon<ChatRequest, ChatResponse, PipelineError, AppResources> {
    Axon::<ChatRequest, ChatRequest, PipelineError, AppResources>::new("llm-chat")
        .then(ClassifyIntent)      // ChatRequest -> Intent
        .then(ExecuteTools)        // Intent -> ToolResults
        .then(SynthesizeResponse)  // ToolResults -> RawResponse
        .then(FormatOutput)        // RawResponse -> ChatResponse
}
}

// docs/03_guides/cookbook_llm_pipeline.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_runtime::Axon;
fn _example() {
use ranvier_runtime::llm::{LlmError, LlmProvider, LlmTransition};

// LlmTransition is a Transition<String, String> (prompt in, response text out)
let classify = LlmTransition::new(LlmProvider::OpenAI)
    .model("gpt-4o")
    .temperature(0.0)
    .max_tokens(100)
    .system_prompt("Classify the user intent as one of: question, action, chitchat");

let pipeline = Axon::typed::<String, LlmError>("classify")
    .then(classify);
}
}

// docs/03_guides/cookbook_llm_pipeline.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use async_trait::async_trait;
use ranvier_core::prelude::*;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum PipelineError { InvalidInput(String), Timeout(String), Provider(String) }
#[derive(Clone, Default)]
pub struct AppResources;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct ChatRequest { pub message: String }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ChatResponse { pub message: String }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Intent { pub required_tools: Vec<String>, pub query: String, pub location: String, pub expression: String }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ToolOutput { pub tool: String, pub value: String }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ToolResults { pub outputs: Vec<ToolOutput> }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct RawResponse { pub text: String }
#[allow(unused_macros)]
macro_rules! stub_impl {
    ($name:ident: $from:ty => $to:ty) => {
        #[async_trait]
        impl Transition<$from, $to> for $name {
            type Error = PipelineError;
            type Resources = AppResources;
            async fn run(&self, _input: $from, _resources: &AppResources, _bus: &mut Bus) -> Outcome<$to, PipelineError> {
                todo!()
            }
        }
    };
}
#[allow(unused_macros)]
macro_rules! stub {
    ($name:ident: $from:ty => $to:ty) => {
        #[derive(Clone)]
        pub struct $name;
        stub_impl!($name: $from => $to);
    };
}
#[derive(Debug, Clone)]
pub struct SelectedTools(pub Vec<String>);
stub_impl!(SearchWeb: Intent => Intent);
stub_impl!(QueryDatabase: Intent => Intent);
stub_impl!(FetchWeather: Intent => Intent);
stub_impl!(CalculateMath: Intent => Intent);
use std::sync::Arc;

use ranvier_runtime::{Axon, ParallelBusPolicy, ParallelStrategy};

#[derive(Clone)]
struct SearchWeb;
#[derive(Clone)]
struct QueryDatabase;
#[derive(Clone)]
struct FetchWeather;
#[derive(Clone)]
struct CalculateMath;

fn tool_executor() -> Axon<Intent, Intent, PipelineError, AppResources> {
    Axon::<Intent, Intent, PipelineError, AppResources>::new("tool-router")
        .then_fn("route-tools", |intent: Intent, bus: &mut Bus| {
            // Share the selected tools with the parallel branches (read-only)
            bus.insert_shared(SelectedTools(intent.required_tools.clone()));
            Outcome::next(intent)
        })
        .parallel_with_bus_policy(
            vec![
                Arc::new(SearchWeb),
                Arc::new(QueryDatabase),
                Arc::new(FetchWeather),
                Arc::new(CalculateMath),
            ],
            ParallelStrategy::AllMustSucceed,
            ParallelBusPolicy::InheritShared,
        )
}
}

// docs/03_guides/cookbook_llm_pipeline.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_compliance::Sensitive;

#[derive(Debug, Clone, serde::Serialize)]
struct UserMessage {
    text: Sensitive<String>,
    user_id: Sensitive<String>,
    session_id: String, // not sensitive
}

// In release mode, Debug/Display output is redacted:
// UserMessage { text: [REDACTED], user_id: [REDACTED], session_id: "sess-123" }

// Inside a Transition, access the actual value:
fn message_text(message: &UserMessage) -> &str {
    message.text.expose()  // expose() gives access to the inner value
}
}

// docs/03_guides/cookbook_llm_pipeline.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
fn _example() {
use ranvier_compliance::{FieldNamePiiDetector, PiiDetector};

let detector = FieldNamePiiDetector::new();

// Scan a JSON payload for PII field names
let findings = detector.scan_value(&serde_json::json!({
    "email": "user@example.com",
    "phone": "555-0123",
    "message": "hello",
}));
// findings: PiiField entries for "email" and "phone" (field_name, category, classification)

// Check a single field name
let is_pii = detector.contains_pii("credit_card");  // true
}
}

// docs/03_guides/cookbook_llm_pipeline.md block 06
#[rustfmt::skip]
mod b06 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use async_trait::async_trait;
use ranvier_core::prelude::*;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum PipelineError { InvalidInput(String), Timeout(String), Provider(String) }
#[derive(Clone, Default)]
pub struct AppResources;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct ChatRequest { pub message: String }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ChatResponse { pub message: String }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Intent { pub required_tools: Vec<String>, pub query: String, pub location: String, pub expression: String }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ToolOutput { pub tool: String, pub value: String }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ToolResults { pub outputs: Vec<ToolOutput> }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct RawResponse { pub text: String }
#[allow(unused_macros)]
macro_rules! stub_impl {
    ($name:ident: $from:ty => $to:ty) => {
        #[async_trait]
        impl Transition<$from, $to> for $name {
            type Error = PipelineError;
            type Resources = AppResources;
            async fn run(&self, _input: $from, _resources: &AppResources, _bus: &mut Bus) -> Outcome<$to, PipelineError> {
                todo!()
            }
        }
    };
}
#[allow(unused_macros)]
macro_rules! stub {
    ($name:ident: $from:ty => $to:ty) => {
        #[derive(Clone)]
        pub struct $name;
        stub_impl!($name: $from => $to);
    };
}
stub!(ClassifyIntent: ChatRequest => Intent);
stub!(ExecuteTools: Intent => ToolResults);
stub!(SynthesizeResponse: ToolResults => RawResponse);
fn _example() {
use ranvier_runtime::{Axon, RetryPolicy};
use std::time::Duration;

let pipeline = Axon::<ChatRequest, ChatRequest, PipelineError, AppResources>::new("resilient-chat")
    .then(ClassifyIntent)
    .then_with_timeout(
        ExecuteTools,
        Duration::from_secs(30),  // tool execution timeout
        || PipelineError::Timeout("tool execution".into()),
    )
    .then_with_retry(
        SynthesizeResponse,
        RetryPolicy::fixed(3, Duration::from_secs(2)),  // 3 retries, 2s apart
    );
}
}

// docs/03_guides/cookbook_llm_pipeline.md block 07
#[rustfmt::skip]
mod b07 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use async_trait::async_trait;
use ranvier_core::prelude::*;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum PipelineError { Provider(String) }
#[derive(Debug, Clone)]
pub struct ChatRequest { pub message: String }
#[derive(Debug, Clone)]
pub struct Intent { pub kind: String }
pub struct Classification { pub raw: String, pub intent: Intent }
pub struct LlmClient;
impl LlmClient {
    async fn classify(&self, _messages: &[Message]) -> Result<Classification, PipelineError> { todo!() }
}
pub struct AppResources { pub llm: LlmClient }
pub struct ClassifyIntent;
#[derive(Debug, Clone)]
struct ConversationHistory(Vec<Message>);

#[derive(Debug, Clone)]
struct Message {
    role: String,  // "user", "assistant", "system"
    content: String,
}

#[async_trait]
impl Transition<ChatRequest, Intent> for ClassifyIntent {
    type Error = PipelineError;
    type Resources = AppResources;

    async fn run(
        &self,
        input: ChatRequest,
        resources: &Self::Resources,
        bus: &mut Bus,
    ) -> Outcome<Intent, Self::Error> {
        // Read conversation history from Bus
        let history = bus.get_cloned::<ConversationHistory>()
            .unwrap_or(ConversationHistory(vec![]));

        // Build prompt with history context
        let mut messages = history.0.clone();
        messages.push(Message {
            role: "user".into(),
            content: input.message.clone(),
        });

        let response = match resources.llm.classify(&messages).await {
            Ok(response) => response,
            Err(e) => return Outcome::Fault(e),
        };

        // Update history in Bus
        let mut updated = history;
        updated.0.push(Message { role: "user".into(), content: input.message });
        updated.0.push(Message { role: "assistant".into(), content: response.raw.clone() });
        bus.insert(updated);

        Outcome::next(response.intent)
    }
}
}

// docs/03_guides/cookbook_llm_pipeline.md block 08
#[rustfmt::skip]
mod b08 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use async_trait::async_trait;
use ranvier_core::prelude::*;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum PipelineError { InvalidInput(String), Timeout(String), Provider(String) }
#[derive(Clone, Default)]
pub struct AppResources;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct ChatRequest { pub message: String }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ChatResponse { pub message: String }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Intent { pub required_tools: Vec<String>, pub query: String, pub location: String, pub expression: String }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ToolOutput { pub tool: String, pub value: String }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ToolResults { pub outputs: Vec<ToolOutput> }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct RawResponse { pub text: String }
#[allow(unused_macros)]
macro_rules! stub_impl {
    ($name:ident: $from:ty => $to:ty) => {
        #[async_trait]
        impl Transition<$from, $to> for $name {
            type Error = PipelineError;
            type Resources = AppResources;
            async fn run(&self, _input: $from, _resources: &AppResources, _bus: &mut Bus) -> Outcome<$to, PipelineError> {
                todo!()
            }
        }
    };
}
#[allow(unused_macros)]
macro_rules! stub {
    ($name:ident: $from:ty => $to:ty) => {
        #[derive(Clone)]
        pub struct $name;
        stub_impl!($name: $from => $to);
    };
}
#[derive(Clone)]
pub struct ToolRouter;
#[derive(Debug, Clone)]
pub struct ToolCallCount(pub usize);
impl ToolOutput { pub fn error(message: String) -> Self { ToolOutput { tool: "error".into(), value: message } } }
async fn search_web(_query: &str, _resources: &AppResources) -> ToolOutput { todo!() }
async fn query_database(_query: &str, _resources: &AppResources) -> ToolOutput { todo!() }
async fn fetch_weather(_location: &str, _resources: &AppResources) -> ToolOutput { todo!() }
async fn calculate(_expression: &str) -> ToolOutput { todo!() }
#[async_trait]
impl Transition<Intent, ToolResults> for ToolRouter {
    type Error = PipelineError;
    type Resources = AppResources;

    async fn run(
        &self,
        input: Intent,
        resources: &Self::Resources,
        bus: &mut Bus,
    ) -> Outcome<ToolResults, Self::Error> {
        let mut results = Vec::new();

        for tool_name in &input.required_tools {
            let result = match tool_name.as_str() {
                "search" => search_web(&input.query, resources).await,
                "database" => query_database(&input.query, resources).await,
                "weather" => fetch_weather(&input.location, resources).await,
                "calculator" => calculate(&input.expression).await,
                unknown => {
                    tracing::warn!("unknown tool: {}", unknown);
                    ToolOutput::error(format!("unknown tool: {}", unknown))
                }
            };
            results.push(result);
        }

        bus.insert(ToolCallCount(results.len()));
        Outcome::next(ToolResults { outputs: results })
    }
}
}

// docs/03_guides/cookbook_llm_pipeline.md block 09
#[rustfmt::skip]
mod b09 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use async_trait::async_trait;
use ranvier_core::prelude::*;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum PipelineError { InvalidInput(String), Timeout(String), Provider(String) }
#[derive(Clone, Default)]
pub struct AppResources;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct ChatRequest { pub message: String }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ChatResponse { pub message: String }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Intent { pub required_tools: Vec<String>, pub query: String, pub location: String, pub expression: String }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ToolOutput { pub tool: String, pub value: String }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ToolResults { pub outputs: Vec<ToolOutput> }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct RawResponse { pub text: String }
#[allow(unused_macros)]
macro_rules! stub_impl {
    ($name:ident: $from:ty => $to:ty) => {
        #[async_trait]
        impl Transition<$from, $to> for $name {
            type Error = PipelineError;
            type Resources = AppResources;
            async fn run(&self, _input: $from, _resources: &AppResources, _bus: &mut Bus) -> Outcome<$to, PipelineError> {
                todo!()
            }
        }
    };
}
#[allow(unused_macros)]
macro_rules! stub {
    ($name:ident: $from:ty => $to:ty) => {
        #[derive(Clone)]
        pub struct $name;
        stub_impl!($name: $from => $to);
    };
}
stub!(ClassifyIntent: ChatRequest => Intent);
stub!(ToolRouter: Intent => ToolResults);
stub!(SynthesizeResponse: ToolResults => RawResponse);
use ranvier::prelude::*;
use ranvier_compliance::{FieldNamePiiDetector, PiiField, Sensitive};
use std::time::Duration;

#[derive(Debug, Clone)]
struct PiiFindings(Vec<PiiField>);

fn agent_pipeline() -> Axon<ChatRequest, ChatResponse, PipelineError, AppResources> {
    Axon::<ChatRequest, ChatRequest, PipelineError, AppResources>::new("llm-agent")
        // Stage 1: Input validation + PII field scan
        .then_fn("validate", |req: ChatRequest, bus: &mut Bus| {
            if req.message.is_empty() {
                return Outcome::fault(PipelineError::InvalidInput("empty message".into()));
            }
            let payload = serde_json::to_value(&req).unwrap_or_default();
            let pii = FieldNamePiiDetector::new().scan_value(&payload);
            if !pii.is_empty() {
                bus.insert(PiiFindings(pii));
            }
            Outcome::next(req)
        })
        // Stage 2: Intent classification (with retry)
        .then_with_retry(ClassifyIntent, RetryPolicy::fixed(2, Duration::from_secs(1)))
        // Stage 3: Tool execution (with timeout)
        .then_with_timeout(ToolRouter, Duration::from_secs(30), || {
            PipelineError::Timeout("tool execution".into())
        })
        // Stage 4: Response synthesis
        .then_with_retry(SynthesizeResponse, RetryPolicy::fixed(2, Duration::from_secs(1)))
        // Stage 5: Format and redact
        .then_fn("format", |raw: RawResponse, bus: &mut Bus| {
            let response = if bus.has::<PiiFindings>() {
                Sensitive::new(raw.text).to_string()  // Display output is redacted
            } else {
                raw.text
            };
            Outcome::next(ChatResponse { message: response })
        })
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    Ranvier::http::<AppResources>()
        .bind("0.0.0.0:8080")
        .guard(RequestIdGuard::<()>::new())
        .guard(AccessLogGuard::<()>::new())
        .guard(RateLimitGuard::<()>::new(60, 60_000))
        .post_typed_json_out("/api/chat", agent_pipeline())
        .run(AppResources::default())
        .await
}
}
