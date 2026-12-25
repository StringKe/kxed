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
fn indexed_select_options_resolve_the_template_but_preserve_exact_overrides() {
    use crate::sdui::fields::select::async_options::{ASYNC_OPTIONS_KEY, loaded};
    use crate::sdui::{RenderOperation, Viewer};
    use std::collections::BTreeMap;

    let state = json!({
        (ASYNC_OPTIONS_KEY): {
            "items.*.color": [{"value":"default","label":"Default"}],
            "items.1.color": [{"value":"special","label":"Special"}],
            "tags.*": [{"value":"tag","label":"Tag"}],
            "groups.*.items.*.color": [{"value":"nested","label":"Nested"}],
            "other": [{"value":"plain","label":"Plain"}]
        }
    });
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let root = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    for index in [0, 1, 2, 9, 10, 37] {
        let scope = format!("items.{index}");
        for ctx in [root, root.for_scope(&scope)] {
            let exact = if index == 1 { "special" } else { "default" };
            for (path, expected) in [
                (format!("items.{index}.color"), Some(exact)),
                (format!("tags.{index}"), Some("tag")),
                (format!("groups.{index}.items.2.color"), Some("nested")),
                (format!("items.x{index}.color"), None),
                (format!("items.{index}.missing"), None),
                ("other".to_owned(), Some("plain")),
            ] {
                let got: Vec<_> = loaded(&path, &ctx)
                    .into_iter()
                    .map(|option| option.value.get(&ctx))
                    .collect();
                let want: Vec<_> = expected.into_iter().map(str::to_owned).collect();
                assert_eq!(got, want, "{path}");
            }
        }
    }
}

#[test]
fn dynamic_and_static_choice_order_is_first_seen_and_label_is_last_seen() {
    let ctx = ClosureCtx::empty();
    for a in ["x", "y", "z"] {
        for b in ["x", "y", "z"] {
            for c in ["x", "y", "z"] {
                for split in 0..=3 {
                    let keys = [a, b, c];
                    let options: Vec<_> = keys
                        .iter()
                        .enumerate()
                        .map(|(i, key)| SelectOption::new(*key, format!("label-{i}")))
                        .collect();
                    let dynamic = options[split..].to_vec();
                    let select = Select::make("choice")
                        .options(options[..split].iter().cloned())
                        .options_with(move |_: &ClosureCtx<'_>| dynamic.clone());
                    let got: Vec<_> = select
                        .resolved_options("choice", &ctx)
                        .into_iter()
                        .map(|option| (option.value.get(&ctx), option.label.get(&ctx)))
                        .collect();
                    let want: Vec<_> = keys
                        .iter()
                        .enumerate()
                        .filter(|(index, key)| !keys[..*index].contains(key))
                        .map(|(_, key)| {
                            let last = keys.iter().rposition(|other| other == key).unwrap();
                            (key.to_string(), format!("label-{last}"))
                        })
                        .collect();
                    assert_eq!(got, want, "{keys:?} split={split}");
                }
            }
        }
    }
}

/// 色点与图标出现在面板选项里，选中后触发键沿用同一个前缀；没声明前缀的选项不多出包裹元素。
#[test]
fn option_lead_renders_in_panel_and_trigger() {
    use crate::sdui::{Color, Icon};
    let html = Select::make("tone")
        .options([
            SelectOption::new("red", "Red").dot(Color::Danger),
            SelectOption::new("star", "Star").icon(Icon::Check),
            SelectOption::new("plain", "Plain"),
        ])
        .value("red")
        .render_to_string();
    assert_eq!(html.matches("kxed-select-option-main").count(), 2, "{html}");
    assert_eq!(
        html.matches("data-kxed-select-lead=\"dot\"").count(),
        2,
        "{html}"
    );
    assert_eq!(
        html.matches("data-kxed-select-lead=\"icon\"").count(),
        1,
        "{html}"
    );
    let trigger = html
        .split("data-livecell-selected-label=\"tone\"")
        .nth(1)
        .unwrap();
    assert!(
        trigger
            .split("</span>")
            .next()
            .unwrap()
            .contains("kxed-select-lead"),
        "{trigger}"
    );
}

/// 多选里每个选项的命令都带上独占取值，单选与没有独占选项的多选只带被点的那一项。
#[test]
fn exclusive_options_travel_with_every_toggle() {
    let options = [
        SelectOption::new("all", "All").exclusive(),
        SelectOption::new("a", "A"),
    ];
    let multiple = Select::make("sites").options(options.clone()).multiple();
    let html = multiple.render_to_string();
    for value in ["all", "a"] {
        let params = format!("[&quot;sites&quot;,&quot;{value}&quot;,[&quot;all&quot;]]");
        assert!(html.contains(&params), "{params} in {html}");
    }
    let single = Select::make("sites").options(options).searchable();
    let html = single.render_to_string();
    assert!(html.contains("[&quot;sites&quot;,&quot;a&quot;]"), "{html}");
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
