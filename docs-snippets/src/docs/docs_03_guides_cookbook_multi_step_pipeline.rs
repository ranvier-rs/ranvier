// Generated from docs/03_guides/cookbook_multi_step_pipeline.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/cookbook_multi_step_pipeline.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
#[derive(Clone, Serialize, Deserialize)] struct UserQuery;
#[derive(Clone, Serialize, Deserialize)] struct ClassifiedQuery;
#[derive(Clone, Serialize, Deserialize)] struct ToolSelection;
#[derive(Clone, Serialize, Deserialize)] struct ToolResult;
#[derive(Clone, Serialize, Deserialize)] struct Response;
#[transition] async fn classify_intent(q: UserQuery) -> Outcome<ClassifiedQuery, String> { todo!(); }
#[transition] async fn select_tool(q: ClassifiedQuery) -> Outcome<ToolSelection, String> { todo!(); }
#[transition] async fn execute_tool(s: ToolSelection) -> Outcome<ToolResult, String> { todo!(); }
#[transition] async fn format_response(r: ToolResult) -> Outcome<Response, String> { todo!(); }
fn _example() {
// Types: UserQuery → ClassifiedQuery → ToolResult → Response
let pipeline = Axon::typed::<UserQuery, String>("agent-pipeline")
    .then(classify_intent)    // UserQuery → ClassifiedQuery
    .then(select_tool)        // ClassifiedQuery → ToolSelection
    .then(execute_tool)       // ToolSelection → ToolResult
    .then(format_response);   // ToolResult → Response
}
}

// docs/03_guides/cookbook_multi_step_pipeline.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
#[derive(Clone, Serialize, Deserialize)] struct RawRecord;
#[derive(Clone, Serialize, Deserialize)] struct ParsedRecord;
#[derive(Clone, Serialize, Deserialize)] struct EnrichedRecord;
#[derive(Clone, Serialize, Deserialize)] struct StorageResult;
#[transition] async fn parse_csv_row(r: RawRecord) -> Outcome<ParsedRecord, String> { todo!(); }
#[transition] async fn enrich_with_lookup(r: ParsedRecord) -> Outcome<EnrichedRecord, String> { todo!(); }
#[transition] async fn validate_schema(r: EnrichedRecord) -> Outcome<EnrichedRecord, String> { todo!(); }
#[transition] async fn write_to_database(r: EnrichedRecord) -> Outcome<StorageResult, String> { todo!(); }
fn _example() {
// Types: RawRecord → ParsedRecord → EnrichedRecord → StorageResult
let etl = Axon::typed::<RawRecord, String>("etl-pipeline")
    .then(parse_csv_row)       // RawRecord → ParsedRecord
    .then(enrich_with_lookup)  // ParsedRecord → EnrichedRecord
    .then(validate_schema)     // EnrichedRecord → EnrichedRecord (filter)
    .then(write_to_database);  // EnrichedRecord → StorageResult
}
}

// docs/03_guides/cookbook_multi_step_pipeline.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
#[derive(Clone, Serialize, Deserialize)] struct SensorReading;
#[derive(Clone, Serialize, Deserialize)] struct NormalizedReading;
#[derive(Clone, Serialize, Deserialize)] struct AnalysisResult;
#[derive(Clone, Serialize, Deserialize)] struct AlertDecision;
#[transition] async fn normalize_reading(r: SensorReading) -> Outcome<NormalizedReading, String> { todo!(); }
#[transition] async fn detect_anomalies(r: NormalizedReading) -> Outcome<AnalysisResult, String> { todo!(); }
#[transition] async fn decide_alert(r: AnalysisResult) -> Outcome<AlertDecision, String> { todo!(); }
fn _example() {
// Types: SensorReading → NormalizedReading → AnalysisResult → AlertDecision
let iot_pipeline = Axon::typed::<SensorReading, String>("iot-analysis")
    .then(normalize_reading)     // SensorReading → NormalizedReading
    .then(detect_anomalies)      // NormalizedReading → AnalysisResult
    .then(decide_alert);         // AnalysisResult → AlertDecision
}
}

// docs/03_guides/cookbook_multi_step_pipeline.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
#[derive(Clone, Serialize, Deserialize)] struct UserQuery;
#[derive(Clone, Serialize, Deserialize)] struct ClassifiedQuery;
struct TextChunk { text: String }
#[transition] async fn classify_intent(q: UserQuery) -> Outcome<ClassifiedQuery, String> { todo!(); }
async fn llm_inference(input: ClassifiedQuery) -> Vec<String> { todo!() }
fn sanitize(chunk: TextChunk) -> TextChunk { chunk }
fn _example() {
use ranvier_macros::streaming_transition;

#[streaming_transition]
async fn generate_tokens(
    input: ClassifiedQuery,
) -> Result<impl Stream<Item = TextChunk> + Send, String> {
    let stream = async_stream::stream! {
        for token in llm_inference(input).await {
            yield TextChunk { text: token };
        }
    };
    Ok(stream)
}

let streaming = Axon::typed::<UserQuery, String>("chat-stream")
    .then(classify_intent)
    .then_stream(generate_tokens)
    .map_items(|chunk| sanitize(chunk));
}
}

// docs/03_guides/cookbook_multi_step_pipeline.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
#[derive(Clone, Serialize, Deserialize)] struct UserQuery { text: String }
#[derive(Clone, Serialize, Deserialize)] struct ClassifiedQuery { text: String, intent: String, confidence: f64 }
struct Intent { label: String, confidence: f64 }
struct Classifier;
impl Classifier { async fn classify(&self, text: &str) -> Intent { todo!() } }
#[allow(non_upper_case_globals)]
static classifier: Classifier = Classifier;
#[transition]
async fn classify_intent(query: UserQuery) -> Outcome<ClassifiedQuery, String> {
    if query.text.is_empty() {
        return Outcome::Fault("Empty query cannot be classified".into());
    }

    let intent = classifier.classify(&query.text).await;
    if intent.confidence < 0.3 {
        return Outcome::Fault(format!(
            "Low confidence ({:.0}%) — cannot route",
            intent.confidence * 100.0
        ));
    }

    Outcome::Next(ClassifiedQuery {
        text: query.text,
        intent: intent.label,
        confidence: intent.confidence,
    })
}
}

// docs/03_guides/cookbook_multi_step_pipeline.md block 06
#[rustfmt::skip]
mod b06 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
#[derive(Clone, Serialize, Deserialize)] struct UserQuery { text: String }
#[derive(Clone, Serialize, Deserialize)] struct ClassifiedQuery { text: String, intent: String, confidence: f64 }
#[derive(Clone, Serialize, Deserialize)] struct ToolResult { output: String }
#[derive(Clone, Serialize, Deserialize)] struct Response { answer: String, confidence: f64 }
#[transition]
async fn classify_intent(
    query: UserQuery,
    bus: &mut Bus,
) -> Outcome<ClassifiedQuery, String> {
    let confidence = 0.92;
    bus.insert(confidence);  // Available to downstream stages
    Outcome::Next(ClassifiedQuery {
        text: query.text,
        intent: "search".into(),
        confidence,
    })
}

#[transition]
async fn format_response(
    result: ToolResult,
    bus: &mut Bus,
) -> Outcome<Response, String> {
    let confidence = bus.get_cloned::<f64>().unwrap_or(0.0);
    Outcome::Next(Response {
        answer: result.output,
        confidence,
    })
}
}
