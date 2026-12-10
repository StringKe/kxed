use super::*;
use crate::sdui::schema::ClosureCtx;
#[cfg(feature = "fly")]
use serde_json::json;

#[test]
fn resolved_options_deduplicates_by_value_preserving_order_and_latest_label() {
    let select = Select::make("role")
        .options([
            SelectOption::new("admin", "Admin Old"),
            SelectOption::new("member", "Member"),
            SelectOption::new("admin", "Admin Static"),
        ])
        .options_with(|_: &ClosureCtx<'_>| {
            vec![
                SelectOption::new("member", "Member Resolved"),
                SelectOption::new("guest", "Guest"),
            ]
        });
    let ctx = ClosureCtx::empty();
    let resolved: Vec<(String, String)> = select
        .resolved_options("role", &ctx)
        .into_iter()
        .map(|opt| (opt.value.get(&ctx), opt.label.get(&ctx)))
        .collect();
    assert_eq!(
        resolved,
        vec![
            ("admin".to_owned(), "Admin Static".to_owned()),
            ("member".to_owned(), "Member Resolved".to_owned()),
            ("guest".to_owned(), "Guest".to_owned()),
        ]
    );
}

#[cfg(feature = "fly")]
#[test]
fn resolved_options_deduplicates_async_options_against_static() {
    let select = Select::make("tenant")
        .options([
            SelectOption::new("t1", "Static T1"),
            SelectOption::new("t2", "Static T2"),
        ])
        .options_async(|_| async { Ok(Vec::new()) });
    let state = json!({
        "$async_options": {
            "tenant": [
                { "value": "t1", "label": "Async T1" },
                { "value": "t3", "label": "Async T3" }
            ]
        }
    });
    let errors = std::collections::BTreeMap::new();
    let viewer = crate::sdui::Viewer::anonymous();
    let ctx = ClosureCtx::for_render(
        &errors,
        &state,
        &viewer,
        crate::sdui::RenderOperation::Direct,
        false,
    );
    let resolved: Vec<(String, String)> = select
        .resolved_options("tenant", &ctx)
        .into_iter()
        .map(|opt| (opt.value.get(&ctx), opt.label.get(&ctx)))
        .collect();
    assert_eq!(
        resolved,
        vec![
            ("t1".to_owned(), "Async T1".to_owned()),
            ("t2".to_owned(), "Static T2".to_owned()),
            ("t3".to_owned(), "Async T3".to_owned()),
        ]
    );
}
