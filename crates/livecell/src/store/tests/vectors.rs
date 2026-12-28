use super::*;

/// 超限向量与浏览器 `setPath` 共用同一份 fixture：任一侧改写 store 即偏离合同。
#[test]
fn rejected_path_vectors_match_the_browser_contract() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/field-store-paths.json"
    ))
    .expect("shared path fixture is valid JSON");
    for case in fixture["rejected"].as_array().expect("rejected vectors") {
        let path = case["path"].as_str().expect("rejected path");
        let mut store = case["store"].clone();
        let expected = store.clone();
        assert_eq!(
            apply_field_operation(&mut store, &update(&format!("field:{path}"), json!("x"))),
            FieldApply::Rejected,
            "path {path} must be rejected"
        );
        assert_eq!(store, expected, "path {path} must not change the store");
    }
}

/// `setPath` 合同的 Rust 侧消费：与浏览器 `web/src/runtime/session/page-restore.ts` 读同一份 `field-store-paths.json` 向量，任一侧偏离即失败。
#[test]
fn applied_path_vectors_match_the_browser_set_path_contract() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/field-store-paths.json"
    ))
    .expect("shared path fixture is valid JSON");
    for case in fixture["cases"].as_array().expect("fixture cases") {
        let mut store = Value::Object(Default::default());
        for step in case["steps"].as_array().expect("fixture steps") {
            let value = step["value"].clone();
            let path = step["path"].as_str().expect("step path");
            assert_eq!(
                apply_field_operation(&mut store, &update(&format!("field:{path}"), value)),
                FieldApply::Written
            );
            assert_eq!(
                store,
                step["store"],
                "case {} diverges at path {path}",
                case["name"].as_str().unwrap_or("")
            );
        }
    }
}
