//! What an execution costs must not grow with the description of its workflow.

use async_trait::async_trait;
use ranvier_core::prelude::*;
use ranvier_runtime::Axon;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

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
struct AddOne;

#[async_trait]
impl Transition<i32, i32> for AddOne {
    type Error = String;
    type Resources = ();
    async fn run(&self, input: i32, _: &(), _: &mut Bus) -> Outcome<i32, String> {
        Outcome::Next(input + 1)
    }
}

async fn allocations(axon: &Axon<i32, i32, String>) -> usize {
    let mut counted = 0;
    // The first execution also fills lazily created state.
    for _ in 0..2 {
        let mut bus = Bus::new();
        let before = ALLOCATIONS.with(Cell::get);
        let report = axon.execute(1, &(), &mut bus).await;
        counted = ALLOCATIONS.with(Cell::get) - before;
        assert!(matches!(
            report,
            ranvier_runtime::ExecutionReport::Unpersisted {
                result: Outcome::Next(2),
                ..
            }
        ));
    }
    counted
}

#[tokio::test]
async fn an_execution_does_not_copy_the_schematic() {
    let plain = Axon::<i32, i32, String>::new("described").then(AddOne);
    let properties: serde_json::Map<_, _> = (0..200)
        .map(|index| {
            (
                format!("field{index}"),
                serde_json::json!({"type": "string"}),
            )
        })
        .collect();
    let described = plain
        .clone()
        .with_input_schema_value(serde_json::json!({"properties": properties}));
    assert_eq!(allocations(&plain).await, allocations(&described).await);
}
