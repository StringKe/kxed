//! 与 `Field::bind` 同一合同：用户选过的值优先，声明的 value/values 只是 default。

use super::render;
use crate::sdui::{Select, SelectOption, ToggleButtonOption, ToggleButtons};
use serde_json::json;

#[test]
fn stored_selections_win_over_declared_defaults() {
    let options = [
        SelectOption::new("open", "Open"),
        SelectOption::new("closed", "Closed"),
    ];
    let html = render(
        json!({"status": "closed"}),
        Select::make("status")
            .options(options.clone())
            .value("open"),
    );
    assert!(!html.contains("<select"), "{html}");
    assert!(
        html.contains("aria-selected=\"true\" data-kxed-value=\"closed\""),
        "{html}"
    );
    assert!(
        html.contains("aria-selected=\"false\" data-kxed-value=\"open\""),
        "{html}"
    );
    assert!(html.contains("value=\"closed\""), "{html}");
    let html = render(
        json!({"status": []}),
        Select::make("status")
            .options(options)
            .multiple()
            .values(["open"]),
    );
    assert!(!html.contains("<select"), "{html}");
    assert!(!html.contains("aria-selected=\"true\""), "{html}");

    let roles = || {
        ToggleButtons::make("roles")
            .options([
                ToggleButtonOption::new("admin", "Admin"),
                ToggleButtonOption::new("editor", "Editor"),
            ])
            .values(vec!["admin".to_string()])
            .multiple()
    };
    let html = render(json!({"roles": ["editor"]}), roles());
    assert!(html.contains("checked data-livecell-bind=\"field:roles\" data-livecell-value=\"array\" name=\"roles\" type=\"checkbox\" value=\"editor\""), "{html}");
    assert!(!html.contains("checked data-livecell-bind=\"field:roles\" data-livecell-value=\"array\" name=\"roles\" type=\"checkbox\" value=\"admin\""), "{html}");
    let html = render(
        json!({"agree": false}),
        ToggleButtons::make("agree").boolean().value("true"),
    );
    assert!(
        html.contains(
            "checked data-livecell-bind=\"field:agree\" data-livecell-value=\"boolean\" name=\"agree\" type=\"radio\" value=\"0\""
        ),
        "{html}"
    );
}
