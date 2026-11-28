// 宏属性写错时的报错快照由 trybuild 记录；缺 `can` 的绑定用例见 `found_without_can.rs`。
#[test]
fn procedure_macro_contract() {
    trybuild::TestCases::new().compile_fail("tests/procedure/ui/fail/*.rs");
}
