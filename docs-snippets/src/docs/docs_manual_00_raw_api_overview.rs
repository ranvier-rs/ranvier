// Generated from docs/manual/00_RAW_API_OVERVIEW.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/manual/00_RAW_API_OVERVIEW.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use async_trait::async_trait;

#[derive(Clone)]
struct MyInternalLogic {
    threshold: i32,
}

#[async_trait]
impl Transition<i32, String> for MyInternalLogic {
    type Error = String;
    type Resources = ();

    async fn run(&self, input: i32, _resources: &(), _bus: &mut Bus) -> Outcome<String, Self::Error> {
        if input > self.threshold {
            Outcome::Next(format!("Value {} is above threshold", input))
        } else {
            Outcome::Branch("low_value".to_string(), None)
        }
    }
}
}

// docs/manual/00_RAW_API_OVERVIEW.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use ranvier_runtime::Axon;
#[derive(Clone)]
struct MyInternalLogic {
    threshold: i32,
}
#[async_trait::async_trait]
impl Transition<i32, String> for MyInternalLogic {
    type Error = String;
    type Resources = ();
    async fn run(&self, _input: i32, _resources: &(), _bus: &mut Bus) -> Outcome<String, String> {
        todo!()
    }
}
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // 1. 수동으로 노드 인스턴스화
    let logic_node = MyInternalLogic { threshold: 10 };

    // 2. Axon 구성
    // Axon::new(label)은 기본적으로 Identity Axon을 생성합니다.
    let axon = Axon::<i32, i32, String>::new("AdvancedCircuit")
        .then(logic_node);

    // ... 실행 로직 ...
    Ok(())
}
}
