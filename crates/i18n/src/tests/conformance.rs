use super::*;
use serde_json::Value;

/// `@kxed/fluent` 的用例读同一份 `conformance.json`，两端对同一条 FTL 必须给出相同文字。
#[test]
fn server_output_matches_the_cases_shared_with_the_javascript_client() {
    let fixture: Value =
        serde_json::from_str(include_str!("conformance.json")).expect("conformance fixture");
    let mut builder = Catalog::builder();
    for (tag, ftl) in fixture["sources"].as_object().expect("sources") {
        builder = builder
            .add_ftl(tag, ftl.as_str().expect("FTL text"))
            .expect("valid FTL");
    }
    let catalog = builder.build();

    let mut mismatches = Vec::new();
    for case in fixture["cases"].as_array().expect("cases") {
        let tag = case["locale"].as_str().expect("locale");
        let key = case["key"].as_str().expect("key");
        let args: Vec<(&str, MessageArg)> = case["args"]
            .as_object()
            .expect("args")
            .iter()
            .map(|(name, value)| {
                let arg = match value {
                    Value::String(text) => MessageArg::from(text.as_str()),
                    other => MessageArg::from(other.as_f64().expect("number argument")),
                };
                (name.as_str(), arg)
            })
            .collect();
        let actual = catalog.message_with(&locale(tag), key, &args);
        let expected = case["text"].as_str().expect("text");
        if actual != expected {
            mismatches.push(format!(
                "{tag} {key} {}: expected {expected:?}, got {actual:?}",
                case["args"]
            ));
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}
