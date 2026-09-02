mod remount;
mod rendering;
mod support;

/// setPath 合同的 Rust 侧消费：与浏览器 dom/field-value.ts 的 setPath 读同一份
/// tests/fixtures/field-store-paths.json 向量，任一侧偏离即 FAIL。
#[test]
fn field_store_path_vectors_match_the_browser_set_path_contract() {
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("../../tests/fixtures/field-store-paths.json"))
            .expect("shared path fixture is valid JSON");
    for case in fixture["cases"].as_array().expect("fixture cases") {
        let mut store = serde_json::Value::Object(Default::default());
        for step in case["steps"].as_array().expect("fixture steps") {
            let value = step["value"].clone();
            let event = crate::ComponentEvent {
                target: format!("field:{}", step["path"].as_str().expect("step path")),
                payload: serde_json::json!({"value": value}),
                operation: crate::ComponentOperation::Update { value },
            };
            assert_eq!(
                crate::schema::store::apply_field_operation(&mut store, &event),
                crate::schema::store::FieldApply::Written
            );
            assert_eq!(
                store,
                step["store"],
                "case {} diverges at path {}",
                case["name"].as_str().unwrap_or(""),
                step["path"].as_str().unwrap_or("")
            );
        }
    }
}
