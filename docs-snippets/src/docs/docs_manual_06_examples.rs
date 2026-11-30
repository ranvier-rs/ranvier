// Generated from docs/manual/06_EXAMPLES.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/manual/06_EXAMPLES.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(serde::Serialize, serde::Deserialize)]
struct UserRequest {
    is_vip: bool,
}
impl UserRequest {
    fn is_valid(&self) -> bool {
        true
    }
}
fn _example() {
let axon = Axon::typed::<UserRequest, String>("Validation Flow")
    // 1. Validate
    .then(FilterNode::new(|data: &UserRequest| data.is_valid()))
    // 2. Branch
    .then(SwitchNode::new(|data: &UserRequest| {
        if data.is_vip {
            "vip_process".to_string()
        } else {
            "standard_process".to_string()
        }
    }));
}
}

// docs/manual/06_EXAMPLES.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
fn _example() {
let axon = Axon::typed::<String, String>("Data Processing")
    .then(StringNode::new(StringOperation::ToUpper))
    .then(StringNode::new(StringOperation::Append("_SUFFIX".to_string())));
}
}

// docs/manual/06_EXAMPLES.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
#[derive(Debug)]
enum MyError {
    CriticalFailure,
}
struct T;
impl T {
    fn has_error(&self) -> bool {
        false
    }
}
struct CustomNode;
#[async_trait::async_trait]
impl Transition<T, T> for CustomNode {
    type Error = MyError;
    type Resources = ();
// Custom Node Example
async fn run(&self, input: T, _resources: &Self::Resources, _bus: &mut Bus) -> Outcome<T, MyError> {
    if input.has_error() {
        return Outcome::fault(MyError::CriticalFailure);
    }
    Outcome::next(input)
}
}
}

// docs/manual/06_EXAMPLES.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
type Id = u64;
struct User;
#[derive(Debug)]
struct Error;
struct UserRepository;
impl UserRepository {
    async fn find_by_id(&self, _id: Id) -> Result<User, Error> {
        todo!()
    }
}
struct FindUser;
#[async_trait::async_trait]
impl Transition<Id, User> for FindUser {
    type Error = Error;
    type Resources = ();
async fn run(&self, input: Id, _resources: &Self::Resources, bus: &mut Bus) -> Outcome<User, Error> {
    // Bus에서 DB Repository를 안전하게 대여
    let repo = bus.get::<UserRepository>().expect("Repository missing");
    
    match repo.find_by_id(input).await {
        Ok(user) => Outcome::next(user),
        Err(e) => Outcome::fault(e),
    }
}
}
}
