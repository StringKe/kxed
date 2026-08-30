#[test]
fn macro_contract_diagnostics() {
    let tests = trybuild::TestCases::new();
    tests.pass("tests/ui/pass/facade_surface.rs");
    tests.compile_fail("tests/ui/fail/*.rs");
}
