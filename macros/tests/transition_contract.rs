#[test]
fn transition_macro_contract() {
    let cases = trybuild::TestCases::new();
    cases.pass("tests/ui/pass/*.rs");
    cases.compile_fail("tests/ui/fail/*.rs");
}

// R12 quotes the `Transition` trait from ranvier-core in its notes, and rustc
// 1.100 adds the trait header to that excerpt. The fixture is the same; the
// expected output follows the compiler (MSRV 1.93 up to 1.99, and 1.100+).
#[rustversion::before(1.100)]
#[test]
fn non_send_resource_contract() {
    trybuild::TestCases::new().compile_fail("tests/ui/r12/rustc_1_93/*.rs");
}

#[rustversion::since(1.100)]
#[test]
fn non_send_resource_contract() {
    trybuild::TestCases::new().compile_fail("tests/ui/r12/rustc_1_100/*.rs");
}

#[cfg(feature = "streaming")]
#[test]
fn streaming_transition_macro_contract() {
    let cases = trybuild::TestCases::new();
    cases.pass("tests/ui/streaming/pass/*.rs");
    cases.compile_fail("tests/ui/streaming/fail/*.rs");
}

#[cfg(not(feature = "streaming"))]
#[test]
fn streaming_transition_macro_requires_feature() {
    let cases = trybuild::TestCases::new();
    cases.compile_fail("tests/ui/streaming/feature_off/*.rs");
}
