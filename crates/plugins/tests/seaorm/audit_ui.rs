// 能编译并运行的用例作为模块由主构建编译；trybuild 只剩 compile_fail，走 cargo check。
#[test]
fn audit_and_tenant_macro_contract() {
    trybuild::TestCases::new().compile_fail("tests/seaorm/ui/fail/*.rs");
}

#[path = "ui/pass/entities.rs"]
#[allow(dead_code, clippy::type_complexity)]
mod entities;
