//! Generated code must not raise lints in user crates: a transition whose body
//! is a single expression used to expand to `{ { expr } }` and warn
//! `unused_braces`, which fails builds that deny warnings (found by the M426 U16
//! documentation compile contract). This file is compiled with those lints
//! denied; it fails to build if the expansion regresses. `Bus` is imported
//! explicitly and used only in signatures: the expansion must use it too.
#![deny(
    unused_braces,
    unused_parens,
    unused_mut,
    unused_variables,
    unused_imports
)]

use ranvier_core::bus::Bus;
use ranvier_core::outcome::Outcome;
use ranvier_macros::transition;

#[derive(Clone)]
struct Db;

#[transition]
async fn input_only(input: i32) -> Outcome<i32, String> {
    Outcome::Next(input + 1)
}

#[transition]
async fn nothing() -> Outcome<i32, String> {
    Outcome::Next(1)
}

#[transition]
async fn with_resources(input: i32, _db: &Db) -> Outcome<i32, String> {
    Outcome::Next(input)
}

#[transition]
async fn with_bus(input: i32, _bus: &mut Bus) -> Outcome<i32, String> {
    Outcome::Next(input)
}

#[transition(resources = Db)]
async fn declared_resources(input: i32) -> Outcome<i32, String> {
    Outcome::Next(input)
}

#[transition]
async fn unreachable_body(_input: i32) -> Outcome<i32, String> {
    todo!()
}

// One-line bodies are the regression case, so rustfmt must not reflow them.
#[rustfmt::skip]
mod one_line {
    use ranvier_core::bus::Bus;
    use ranvier_core::outcome::Outcome;
    use ranvier_macros::transition;

    #[transition]
    pub async fn one_line(input: i32) -> Outcome<i32, String> { Outcome::Next(input) }

    #[transition]
    pub async fn one_line_todo(_input: i32) -> Outcome<i32, String> { todo!() }

    #[transition]
    pub async fn unit_resources(input: i32, _resources: &()) -> Outcome<i32, String> { Outcome::Next(input) }

    #[transition]
    pub async fn bus_read(_input: (), bus: &mut Bus) -> Outcome<i32, String> { Outcome::Next(bus.get_cloned::<i32>().unwrap_or(0)) }
}

#[cfg(feature = "streaming")]
#[rustfmt::skip]
mod streaming {
    use std::{
        convert::Infallible,
        pin::Pin,
        task::{Context, Poll},
    };

    use ranvier_core::__macro_support::futures_core::Stream;
    use ranvier_macros::streaming_transition;

    pub struct Values(std::vec::IntoIter<i32>);

    impl Stream for Values {
        type Item = i32;

        fn poll_next(mut self: Pin<&mut Self>, _context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
            Poll::Ready(self.0.next())
        }
    }

    #[streaming_transition]
    pub async fn one_line_stream(input: i32) -> Result<impl Stream<Item = i32> + Send, Infallible> { Ok(Values(vec![input].into_iter())) }

    #[streaming_transition]
    pub async fn one_line_boxed(input: i32) -> Result<Pin<Box<dyn Stream<Item = i32> + Send>>, Infallible> { Ok(Box::pin(Values(vec![input].into_iter()))) }
}

#[test]
fn single_expression_bodies_expand_without_lints() {
    // Compiling this file is the test; the lints above are denied.
    let _ = (
        input_only,
        nothing,
        with_resources,
        with_bus,
        declared_resources,
        unreachable_body,
    );
    let _ = (
        one_line::one_line,
        one_line::one_line_todo,
        one_line::unit_resources,
        one_line::bus_read,
    );
    #[cfg(feature = "streaming")]
    let _ = (streaming::one_line_stream, streaming::one_line_boxed);
}
