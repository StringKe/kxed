use super::code_names::{check, collect, shared_constants};
use std::collections::BTreeSet;

const DEFINING: &str = "pub const TENANT_GONE_CODE: &str = \"fly_tenant_gone_error\";\npub const LOCAL_CODE: &str = \"fly_shared_busy\";\n";
const USING: &str = "const LOCAL_CODE: &str = \"fly_local_busy\";\nfn gone() -> AppErr { AppErr::new(s, m).with_code(TENANT_GONE_CODE) }\nfn busy() -> AppErr { AppErr::new(s, m).with_code(LOCAL_CODE) }\nimpl CallFailure for E {\n    fn code(&self) -> &'static str { TENANT_GONE_CODE }\n}\n";

/// `with_code(CONST)` 与 `code()` 里的常量定义在另一个文件时照样收集，违例照样报出；本文件的同名常量优先。
#[test]
fn constants_defined_in_another_file_are_resolved() {
    let shared = shared_constants([DEFINING, USING]);
    let produced = collect(USING, &shared);
    let expected: BTreeSet<String> = ["fly_tenant_gone_error", "fly_local_busy"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    assert_eq!(produced, expected);
    assert_eq!(
        check(&produced),
        [
            "error code `fly_tenant_gone_error` ends with `_error`; end it with `_failed`, or `_internal` for a defect (docs/maintainers/NAMING.md section 6)"
        ]
    );
}

/// `with_code(super::admin::CONST)` 按路径最后一段解析常量。
#[test]
fn a_path_qualified_constant_is_resolved() {
    let shared = shared_constants([DEFINING]);
    let using =
        "fn gone() -> AppErr { AppErr::new(s, m).with_code(super::admin::TENANT_GONE_CODE) }\n";
    let produced = collect(using, &shared);
    assert_eq!(
        produced,
        BTreeSet::from(["fly_tenant_gone_error".to_owned()])
    );
}

/// 不同文件的同名常量取值不同时，本文件没有定义就逐个检查全部取值。
#[test]
fn every_value_of_an_ambiguous_shared_constant_is_checked() {
    let other = "const LOCAL_CODE: &str = \"fly_local_busy\";\n";
    let shared = shared_constants([DEFINING, other]);
    let using = "fn busy() -> AppErr { AppErr::new(s, m).with_code(LOCAL_CODE) }\n";
    let produced = collect(using, &shared);
    assert_eq!(produced.len(), 2, "{produced:?}");
    assert!(produced.contains("fly_shared_busy") && produced.contains("fly_local_busy"));
}
