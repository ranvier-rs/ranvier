// Generated from docs/03_guides/cookbook_streaming_patterns.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/cookbook_streaming_patterns.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(Clone)] pub struct ClassifiedChat { pub message: String }
fn generate_tokens(message: &str) -> impl Iterator<Item = String> { std::iter::empty() }
use async_trait::async_trait;
use futures_core::Stream;
use ranvier_core::bus::Bus;
use ranvier_core::streaming::StreamingTransition;
use std::pin::Pin;

#[derive(Debug, Clone)]
struct ChatChunk {
    text: String,
    index: u32,
}

#[derive(Clone)]
struct TokenStream;

#[async_trait]
impl StreamingTransition<ClassifiedChat> for TokenStream {
    type Item = ChatChunk;
    type Error = String;
    type Resources = ();

    async fn run_stream(
        &self,
        input: ClassifiedChat,
        _resources: &(),
        _bus: &mut Bus,
    ) -> Result<Pin<Box<dyn Stream<Item = ChatChunk> + Send>>, String> {
        let stream = async_stream::stream! {
            for (i, token) in generate_tokens(&input.message).enumerate() {
                yield ChatChunk { text: token, index: i as u32 };
            }
        };
        Ok(Box::pin(stream))
    }
}
}

// docs/03_guides/cookbook_streaming_patterns.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)] pub struct ChatRequest { pub message: String }
#[derive(Debug, Clone, Serialize, Deserialize)] pub struct ClassifiedChat { pub message: String, pub prompt: String }
#[derive(Debug, Clone, Serialize, Deserialize)] pub struct ChatChunk { pub text: String, pub index: u32 }
#[derive(Clone)] pub struct ClassifyIntent;
#[async_trait::async_trait]
impl Transition<ChatRequest, ClassifiedChat> for ClassifyIntent {
    type Error = String;
    type Resources = ();
    async fn run(&self, input: ChatRequest, _r: &(), _b: &mut Bus) -> Outcome<ClassifiedChat, String> { todo!() }
}
#[derive(Clone)] pub struct TokenStream;
#[async_trait::async_trait]
impl ranvier_core::streaming::StreamingTransition<ClassifiedChat> for TokenStream {
    type Item = ChatChunk;
    type Error = String;
    type Resources = ();
    async fn run_stream(&self, input: ClassifiedChat, _r: &(), _b: &mut Bus)
        -> Result<std::pin::Pin<Box<dyn futures_core::Stream<Item = ChatChunk> + Send>>, String> { todo!() }
}
fn _example() {
use ranvier_runtime::Axon;

let pipeline = Axon::typed::<ChatRequest, String>("chat-stream")
    .then(ClassifyIntent)       // ChatRequest -> ClassifiedChat
    .then_stream(TokenStream);  // ClassifiedChat -> Stream<ChatChunk>
}
}

// docs/03_guides/cookbook_streaming_patterns.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)] pub struct ChatRequest { pub message: String }
#[derive(Debug, Clone, Serialize, Deserialize)] pub struct ClassifiedChat { pub message: String, pub prompt: String }
#[derive(Debug, Clone, Serialize, Deserialize)] pub struct ChatChunk { pub text: String, pub index: u32 }
#[derive(Clone)] pub struct ClassifyIntent;
#[async_trait::async_trait]
impl Transition<ChatRequest, ClassifiedChat> for ClassifyIntent {
    type Error = String;
    type Resources = ();
    async fn run(&self, input: ChatRequest, _r: &(), _b: &mut Bus) -> Outcome<ClassifiedChat, String> { todo!() }
}
pub struct LlmClient;
impl LlmClient {
    pub async fn chat_stream(&self, prompt: &str)
        -> Result<std::pin::Pin<Box<dyn futures_core::Stream<Item = ChatChunk> + Send>>, LlmError> { todo!() }
}
pub struct AppResources { pub llm: LlmClient }
use ranvier_macros::streaming_transition;

#[streaming_transition]
async fn synthesize_stream(
    input: ClassifiedChat,
    resources: &AppResources,
    bus: &mut Bus,
) -> Result<impl Stream<Item = ChatChunk> + Send, LlmError> {
    let stream = resources.llm.chat_stream(&input.prompt).await?;
    Ok(stream)
}
}

// docs/03_guides/cookbook_streaming_patterns.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)] pub struct ChatRequest { pub message: String }
#[derive(Debug, Clone, Serialize, Deserialize)] pub struct ClassifiedChat { pub message: String, pub prompt: String }
#[derive(Debug, Clone, Serialize, Deserialize)] pub struct ChatChunk { pub text: String, pub index: u32 }
#[derive(Clone)] pub struct ClassifyIntent;
#[async_trait::async_trait]
impl Transition<ChatRequest, ClassifiedChat> for ClassifyIntent {
    type Error = String;
    type Resources = ();
    async fn run(&self, input: ChatRequest, _r: &(), _b: &mut Bus) -> Outcome<ClassifiedChat, String> { todo!() }
}
#[streaming_transition]
async fn synthesize_stream(input: ClassifiedChat) -> Result<impl Stream<Item = ChatChunk> + Send, String> { Ok(futures_util::stream::empty()) }
fn redact_pii(text: &str) -> String { todo!() }
fn _example() {
let pipeline = Axon::typed::<ChatRequest, String>("chat-stream")
    .then(ClassifyIntent)
    .then_stream(synthesize_stream)
    .map_items(|chunk: ChatChunk| {
        ChatChunk {
            text: redact_pii(&chunk.text),
            ..chunk
        }
    });
}
}

// docs/03_guides/cookbook_streaming_patterns.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)] pub struct ChatRequest { pub message: String }
#[derive(Debug, Clone, Serialize, Deserialize)] pub struct ClassifiedChat { pub message: String, pub prompt: String }
#[derive(Debug, Clone, Serialize, Deserialize)] pub struct ChatChunk { pub text: String, pub index: u32 }
#[derive(Clone)] pub struct ClassifyIntent;
#[async_trait::async_trait]
impl Transition<ChatRequest, ClassifiedChat> for ClassifyIntent {
    type Error = String;
    type Resources = ();
    async fn run(&self, input: ChatRequest, _r: &(), _b: &mut Bus) -> Outcome<ClassifiedChat, String> { todo!() }
}
async fn _example(
    cors_config: CorsConfig,
    streaming_pipeline: StreamingAxon<ChatRequest, ClassifiedChat, ChatChunk, String, ()>,
    batch_pipeline: Axon<ChatRequest, serde_json::Value, String, ()>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier_http::prelude::*;
use ranvier_guard::prelude::*;

Ranvier::http()
    .bind("127.0.0.1:3000")
    .guard(CorsGuard::<()>::new(cors_config))
    .guard(AccessLogGuard::<()>::new())
    .post_sse_typed::<ChatRequest, _, _, _>("/api/chat/stream", streaming_pipeline)
    .post_typed::<ChatRequest, _, _>("/api/chat", batch_pipeline)
    .run(())
    .await?;
Ok(())
}
}

// docs/03_guides/cookbook_streaming_patterns.md block 06
#[rustfmt::skip]
mod b06 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
use std::time::Duration;
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)] pub struct ChatRequest { pub message: String }
#[derive(Debug, Clone, Serialize, Deserialize)] pub struct ClassifiedChat { pub message: String, pub prompt: String }
#[derive(Debug, Clone, Serialize, Deserialize)] pub struct ChatChunk { pub text: String, pub index: u32 }
#[derive(Clone)] pub struct ClassifyIntent;
#[async_trait::async_trait]
impl Transition<ChatRequest, ClassifiedChat> for ClassifyIntent {
    type Error = String;
    type Resources = ();
    async fn run(&self, input: ChatRequest, _r: &(), _b: &mut Bus) -> Outcome<ClassifiedChat, String> { todo!() }
}
fn _example(
    streaming_pipeline: StreamingAxon<ChatRequest, ClassifiedChat, ChatChunk, String, ()>,
) -> HttpIngress<()> {
Ranvier::http()
    .on_stream_retained(|held: RetainedStream| {
        tokio::spawn(async move {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
            // Undo retained compensation one row at a time (LIFO), then release.
            while held.report.reconcile_next_local_compensation_until(deadline).await.is_ok() {}
            if held.report.release_settled_until(deadline).await.is_err() {
                tracing::warn!(path = %held.path, "stream still needs manual reconciliation");
            }
        });
    })
    .post_sse_typed::<ChatRequest, _, _, _>("/api/chat/stream", streaming_pipeline)
}
}

// docs/03_guides/cookbook_streaming_patterns.md block 07
#[rustfmt::skip]
mod b07 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)] pub struct ChatRequest { pub message: String }
#[derive(Debug, Clone, Serialize, Deserialize)] pub struct ClassifiedChat { pub message: String, pub prompt: String }
#[derive(Debug, Clone, Serialize, Deserialize)] pub struct ChatChunk { pub text: String, pub index: u32 }
#[derive(Clone)] pub struct ClassifyIntent;
#[async_trait::async_trait]
impl Transition<ChatRequest, ClassifiedChat> for ClassifyIntent {
    type Error = String;
    type Resources = ();
    async fn run(&self, input: ChatRequest, _r: &(), _b: &mut Bus) -> Outcome<ClassifiedChat, String> { todo!() }
}
#[derive(Clone)] pub struct TokenStream;
#[async_trait::async_trait]
impl ranvier_core::streaming::StreamingTransition<ClassifiedChat> for TokenStream {
    type Item = ChatChunk;
    type Error = String;
    type Resources = ();
    async fn run_stream(&self, input: ClassifiedChat, _r: &(), _b: &mut Bus)
        -> Result<std::pin::Pin<Box<dyn futures_core::Stream<Item = ChatChunk> + Send>>, String> { todo!() }
}
fn _example() {
use ranvier_core::streaming::StreamTimeoutConfig;
use ranvier_runtime::Axon;
use std::time::Duration;

let pipeline = Axon::typed::<ChatRequest, String>("chat-timeout")
    .then(ClassifyIntent)
    .then_stream_with_timeout(TokenStream, StreamTimeoutConfig {
        init: Some(Duration::from_secs(10)),
        idle: Some(Duration::from_secs(30)),
        total: Some(Duration::from_secs(300)),
    });
}
}

// docs/03_guides/cookbook_streaming_patterns.md block 08
#[rustfmt::skip]
mod b08 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)] pub struct ChatRequest { pub message: String }
#[derive(Debug, Clone, Serialize, Deserialize)] pub struct ClassifiedChat { pub message: String, pub prompt: String }
#[derive(Debug, Clone, Serialize, Deserialize)] pub struct ChatChunk { pub text: String, pub index: u32 }
#[derive(Clone)] pub struct ClassifyIntent;
#[async_trait::async_trait]
impl Transition<ChatRequest, ClassifiedChat> for ClassifyIntent {
    type Error = String;
    type Resources = ();
    async fn run(&self, input: ChatRequest, _r: &(), _b: &mut Bus) -> Outcome<ClassifiedChat, String> { todo!() }
}
async fn _example(
    streaming_pipeline: StreamingAxon<ChatRequest, ClassifiedChat, ChatChunk, String, ()>,
    request: ChatRequest,
) {
let collecting_pipeline = streaming_pipeline.collect_into_vec();
// Type: CollectedStreamingAxon<ChatRequest, ClassifiedChat, ChatChunk, String, ()>

let mut bus = Bus::new();
let report = collecting_pipeline.execute(request, &(), &mut bus).await;
let StreamInitializationReport::Ready { value: collected, .. } = report else {
    panic!("stream did not start; inspect the rejection report");
};
assert_eq!(collected.items.len(), 15);
}
}

// docs/03_guides/cookbook_streaming_patterns.md block 09
#[rustfmt::skip]
mod b09 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)] pub struct ChatRequest { pub message: String }
#[derive(Debug, Clone, Serialize, Deserialize)] pub struct ClassifiedChat { pub message: String, pub prompt: String }
#[derive(Debug, Clone, Serialize, Deserialize)] pub struct ChatChunk { pub text: String, pub index: u32 }
#[derive(Clone)] pub struct ClassifyIntent;
#[async_trait::async_trait]
impl Transition<ChatRequest, ClassifiedChat> for ClassifyIntent {
    type Error = String;
    type Resources = ();
    async fn run(&self, input: ChatRequest, _r: &(), _b: &mut Bus) -> Outcome<ClassifiedChat, String> { todo!() }
}
fn streaming_pipeline() -> StreamingAxon<ChatRequest, ClassifiedChat, ChatChunk, String, ()> { todo!() }
fn sample_request() -> ChatRequest { todo!() }
use ranvier_runtime::StreamInitializationReport;
use ranvier_test::{TestBus, TestAxon, assert_stream_items};

#[tokio::test] #[ignore = "docs-snippets: compile-only"]
async fn test_streaming_pipeline() {
    let report = TestAxon::run_stream(
        streaming_pipeline(),
        sample_request(),
        &(),
        TestBus::new(),
    )
    .await;
    let StreamInitializationReport::Ready { value: collected, .. } = report else {
        panic!("stream did not start; inspect the rejection report");
    };
    let items = collected.items;

    // Assert item count
    assert_stream_items!(items, 15);

    // Assert count + inspect first item
    assert_stream_items!(items, 15, |first: &ChatChunk| {
        assert_eq!(first.text, "Hello");
    });
}
}
