// Generated from docs/02_api_spec/macro_contract.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/02_api_spec/macro_contract.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
type _Return<Output, Error> =
Outcome<Output, Error>
;
}

// docs/02_api_spec/macro_contract.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[transition]
async fn greet() -> Outcome<(), String> {
    Outcome::Next(())
}
fn _example() {
let hello = Axon::<(), (), String>::new("hello").then(greet);
}
}
