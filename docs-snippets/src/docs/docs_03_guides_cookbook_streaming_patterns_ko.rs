// Generated from docs/03_guides/cookbook_streaming_patterns_ko.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/cookbook_streaming_patterns_ko.md block 01: same code as docs/03_guides/cookbook_streaming_patterns.md block 01

// docs/03_guides/cookbook_streaming_patterns_ko.md block 02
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
// 결과 타입: StreamingAxon<ChatRequest, ClassifiedChat, ChatChunk, String, ()>
}
}

// docs/03_guides/cookbook_streaming_patterns_ko.md block 03: same code as docs/03_guides/cookbook_streaming_patterns.md block 03

// docs/03_guides/cookbook_streaming_patterns_ko.md block 04: same code as docs/03_guides/cookbook_streaming_patterns.md block 04

// docs/03_guides/cookbook_streaming_patterns_ko.md block 05: same code as docs/03_guides/cookbook_streaming_patterns.md block 05

// docs/03_guides/cookbook_streaming_patterns_ko.md block 06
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
            // 남은 보상을 한 행씩(LIFO) 실행한 뒤 놓는다.
            while held.report.reconcile_next_local_compensation_until(deadline).await.is_ok() {}
            if held.report.release_settled_until(deadline).await.is_err() {
                tracing::warn!(path = %held.path, "수동 조정이 필요한 stream");
            }
        });
    })
    .post_sse_typed::<ChatRequest, _, _, _>("/api/chat/stream", streaming_pipeline)
}
}

// docs/03_guides/cookbook_streaming_patterns_ko.md block 07: same code as docs/03_guides/cookbook_streaming_patterns.md block 07

// docs/03_guides/cookbook_streaming_patterns_ko.md block 08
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
// 타입: CollectedStreamingAxon<ChatRequest, ClassifiedChat, ChatChunk, String, ()>

let mut bus = Bus::new();
let report = collecting_pipeline.execute(request, &(), &mut bus).await;
let StreamInitializationReport::Ready { value: collected, .. } = report else {
    panic!("stream이 시작되지 않음; 거부 보고서를 확인");
};
assert_eq!(collected.items.len(), 15);
}
}

// docs/03_guides/cookbook_streaming_patterns_ko.md block 09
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
        panic!("stream이 시작되지 않음; 거부 보고서를 확인");
    };
    let items = collected.items;

    // item 개수 검증
    assert_stream_items!(items, 15);

    // 개수 검증 + 첫 item 내용 검증
    assert_stream_items!(items, 15, |first: &ChatChunk| {
        assert_eq!(first.text, "Hello");
    });
}
}
