use super::{Repeater, RepeaterColumn, RepeaterItem};
use crate::sdui::schema::{AsField, ClosureCtx};
pub(super) use crate::sdui::strip_kx_anchors;
use crate::sdui::{
    Condition, Dehydrator, RenderOperation, Schema, SchemaComponentExt, TextInput, Validator,
    Viewer,
};
use serde_json::json;
use std::collections::BTreeMap;

mod modes;
mod unique;

fn members() -> Repeater {
    Repeater::make("members").items([
        RepeaterItem::make("alice").schema(Schema::new().component(TextInput::make("email"))),
        RepeaterItem::make("bob").schema(Schema::new().component(TextInput::make("email"))),
    ])
}

fn with_state(state: serde_json::Value, body: impl Fn(&ClosureCtx<'_>) -> String) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    body(&ctx)
}

#[test]
fn collapsed_except_first_opens_only_the_first_item() {
    let html = members().collapsed_except_first().render_to_string();
    assert_eq!(html.matches("{open: true}").count(), 1, "{html}");
    assert!(
        html.find("{open: true}") < html.find("{open: false}"),
        "{html}"
    );
}

#[test]
fn collapsible_items_toggle_local_alpine_state_only() {
    let html = members().collapsed().render_to_string();
    assert!(
        html.contains("x-data=\"kxedCollectionItem({open: false})\""),
        "{html}"
    );
    assert!(html.contains("x-on:click=\"toggleItem()\""), "{html}");
    assert!(html.contains("aria-label=\"Toggle Item 1\""), "{html}");
    // 折叠键排在删除之后，读屏与键盘顺序同视觉顺序。
    assert!(
        html.find("aria-label=\"Remove Item 1\"") < html.find("aria-label=\"Toggle Item 1\""),
        "{html}"
    );
    assert!(html.contains("class=\"kxed-repeater-body\""), "{html}");
    assert!(html.contains("x-show=\"open\""), "{html}");
    assert!(
        html.contains("x-transition:enter=\"kxed-item-body-enter\""),
        "{html}"
    );
    assert!(
        html.contains("x-transition:leave-end=\"kxed-item-body-hidden\""),
        "{html}"
    );
    assert!(
        !html.contains("data-livecell-click=\"$field.collapse\""),
        "{html}"
    );

    let plain = members().render_to_string();
    assert!(!plain.contains("x-show=\"open\""), "{plain}");
    assert!(!plain.contains("kxed-repeater-body"), "{plain}");
}

#[test]
fn item_count_bounds_remove_the_buttons_that_would_break_them() {
    let capped = members().max_items(2).render_to_string();
    assert!(
        !capped.contains("data-livecell-click=\"$field.add\""),
        "{capped}"
    );

    let floored = members().min_items(2).render_to_string();
    assert!(!floored.contains("aria-label=\"Remove "), "{floored}");
    assert!(
        floored.contains("aria-label=\"Move down Item 1\""),
        "{floored}"
    );

    let fixed = members().without_reordering().render_to_string();
    assert!(!fixed.contains("aria-label=\"Move down "), "{fixed}");
    assert!(fixed.contains("aria-label=\"Remove Item 1\""), "{fixed}");
}

#[test]
fn row_buttons_and_item_groups_are_named_after_the_item() {
    let html = members()
        .item_label(|_: &ClosureCtx<'_>| "Ada".to_string())
        .render_to_string();
    assert!(html.contains("role=\"group\" aria-label=\"Ada\""), "{html}");
    assert!(html.contains("aria-label=\"Remove Ada\""), "{html}");
    assert!(html.contains("aria-label=\"Move up Ada\""), "{html}");
}

#[test]
fn row_button_names_follow_the_word_order_of_the_language() {
    let hi = crate::sdui::i18n::Locale::parse("hi").unwrap();
    let page = crate::sdui::RenderCtx::new("p", 0).with_locale(&hi, None);
    let html = members().render_schema_to_string(&ClosureCtx::empty().with_page_language(page));
    for name in ["आइटम 1 हटाएं", "आइटम 1 ऊपर ले जाएं"] {
        assert!(html.contains(&format!("aria-label=\"{name}\"")), "{html}");
    }
}

/// 删除是 subtle 的危险色 ActionIcon，颜色挂在与语言无关的 class 上，中文界面里同样生效。
#[test]
fn the_remove_button_is_a_danger_action_icon_in_every_locale() {
    let zh = crate::sdui::i18n::Locale::parse("zh-CN").unwrap();
    let page = crate::sdui::RenderCtx::new("p", 0).with_locale(&zh, None);
    let html = members().render_schema_to_string(&ClosureCtx::empty().with_page_language(page));
    assert!(html.contains("aria-label=\"移除 第 1 项\""), "{html}");
    assert!(!html.contains("role=\"tooltip\""), "{html}");
    assert_eq!(
        html.matches("kxed-action-icon kxed-color-danger kxed-button-subtle")
            .count(),
        2,
        "{html}"
    );
}

#[test]
fn item_count_bounds_are_also_judged_on_the_server() {
    let short = with_state(json!({"members": [{"id": "1"}]}), |ctx: &ClosureCtx<'_>| {
        Repeater::make("members")
            .min_items(2)
            .as_field()
            .validate(ctx)
            .join("|")
    });
    assert_eq!(short, "The members field must have at least 2 items");

    let long = with_state(
        json!({"members": [{"id": "1"}, {"id": "2"}]}),
        |ctx: &ClosureCtx<'_>| {
            Repeater::make("members")
                .max_items(1)
                .as_field()
                .validate(ctx)
                .join("|")
        },
    );
    assert_eq!(long, "The members field must not have more than 1 items");
}

/// 复制按钮只带条目身份：副本由服务端在应用时按身份取条目，按钮上没有渲染时的条目值。
#[test]
fn cloning_sends_the_item_identity_to_field_duplicate() {
    let html = with_state(
        json!({"members": [{"id": "7", "email": "a@b.c"}]}),
        |ctx: &ClosureCtx<'_>| {
            Repeater::make("members")
                .cloneable()
                .schema(Schema::new().component(TextInput::make("email")))
                .render_schema_to_string(ctx)
        },
    );
    let clone = "aria-label=\"Clone Item 1\"";
    let params = "data-livecell-click=\"$field.duplicate\" data-livecell-params=\"[&quot;members&quot;,0,{&quot;id&quot;:&quot;7&quot;}]\"";
    assert!(html.contains(clone), "{html}");
    assert!(html.contains(params), "{html}");
    assert!(!html.contains("&quot;email&quot;"), "{html}");
}

#[test]
fn cloning_puts_no_unrendered_item_values_on_the_page() {
    let html = with_state(
        json!({"members": [{
            "id": "7",
            "email": "a@b.c",
            "note": "hidden-note",
            "password_hash": "secret-hash"
        }]}),
        |ctx: &ClosureCtx<'_>| {
            Repeater::make("members")
                .cloneable()
                .schema(
                    Schema::new()
                        .component(TextInput::make("email"))
                        .component(TextInput::make("note").visible(false)),
                )
                .render_schema_to_string(ctx)
        },
    );
    assert!(
        html.contains("[&quot;members&quot;,0,{&quot;id&quot;:&quot;7&quot;}]"),
        "{html}"
    );
    assert!(!html.contains("secret-hash"), "{html}");
    assert!(!html.contains("hidden-note"), "{html}");
}

/// 可复制字段的路径取自正常渲染本身：打开 cloneable 不能让条目子字段多渲染一遍。
#[test]
fn cloneable_items_render_their_fields_once_and_clone_nested_rendered_fields() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let state = json!({"members": [
        {"id": "1", "email": "a@b.c", "phones": [{"id": "p", "number": "555", "pin": "0000"}]},
        {"id": "2", "email": "d@e.f", "phones": []},
    ]});
    let render = |cloneable: bool| {
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&calls);
        let number = TextInput::make("number").label(move |_: &ClosureCtx<'_>| {
            counted.fetch_add(1, Ordering::SeqCst);
            "Number".to_string()
        });
        let mut phones = Repeater::make("phones").schema(Schema::new().component(number));
        let mut members = Repeater::make("members");
        if cloneable {
            phones = phones.cloneable();
            members = members.cloneable();
        }
        let members = members.schema(
            Schema::new()
                .component(TextInput::make("email"))
                .component(phones),
        );
        let html = with_state(state.clone(), |ctx: &ClosureCtx<'_>| {
            members.render_schema_to_string(ctx)
        });
        (html, calls.load(Ordering::SeqCst))
    };
    let (plain, plain_calls) = render(false);
    let (html, calls) = render(true);
    assert!(plain_calls > 0, "{plain}");
    assert_eq!(calls, plain_calls, "cloneable added a render pass");
    assert!(
        html.contains("[&quot;members.@1.phones&quot;,0,{&quot;id&quot;:&quot;p&quot;}]"),
        "{html}"
    );
    assert!(!html.contains("0000"), "{html}");
}

/// 声明条目按 key 建一次映射再查表：1000 条 store 条目对 1000 条声明，声明 key 的求值次数随条目数线性增长，逐条线性查找会到 50 万次以上。
#[test]
fn declared_items_are_matched_by_one_key_index() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    const ITEMS: usize = 1_000;
    let calls = Arc::new(AtomicUsize::new(0));
    let declared = (0..ITEMS).map(|index| {
        let calls = Arc::clone(&calls);
        RepeaterItem::make(move |_: &ClosureCtx<'_>| {
            calls.fetch_add(1, Ordering::SeqCst);
            format!("k{index}")
        })
    });
    let members = Repeater::make("members").items(declared);
    let owned: Vec<_> = (0..ITEMS)
        .map(|index| json!({"id": format!("k{index}")}))
        .collect();
    let html = with_state(json!({ "members": owned }), |ctx: &ClosureCtx<'_>| {
        members.render_schema_to_string(ctx)
    });
    assert!(
        html.contains("repeater:members:k999"),
        "the last item is rendered"
    );
    let calls = calls.load(Ordering::SeqCst);
    assert!(
        calls >= ITEMS,
        "each declared key is read for the index: {calls}"
    );
    assert!(calls <= 4 * ITEMS, "key reads grow linearly: {calls}");
}

#[test]
fn item_label_falls_back_to_content_and_stays_per_item() {
    let html = strip_kx_anchors(&with_state(
        json!({"members": [{"id": "1", "email": "a@b.c"}, {"id": "2", "email": "d@e.f"}]}),
        |ctx: &ClosureCtx<'_>| {
            Repeater::make("members")
                .item_label(|ctx: &ClosureCtx<'_>| {
                    ctx.get("email")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("")
                        .to_string()
                })
                .schema(Schema::new().component(TextInput::make("email")))
                .render_schema_to_string(ctx)
        },
    ));
    assert!(
        html.contains("class=\"kxed-repeater-label\">a@b.c</span>"),
        "{html}"
    );
    assert!(
        html.contains("class=\"kxed-repeater-label\">d@e.f</span>"),
        "{html}"
    );
}

#[test]
fn sort_controls_lead_the_item_header() {
    let html = members()
        .item_label(|_: &ClosureCtx<'_>| "Ada".to_string())
        .render_to_string();
    assert!(
        html.find("kxed-repeater-order") < html.find("kxed-repeater-label"),
        "{html}"
    );
}

#[test]
fn item_color_is_whitelisted_and_status_is_readable_text() {
    let html = with_state(
        json!({"members": [{"c": "#ffda80"}, {"c": "red;position:fixed"}]}),
        |ctx: &ClosureCtx<'_>| {
            Repeater::make("members")
                .item_color(|ctx: &ClosureCtx<'_>| {
                    ctx.get("c")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("")
                        .to_string()
                })
                .item_status(|_: &ClosureCtx<'_>| ("13/13".to_string(), crate::sdui::Color::Gray))
                .schema(Schema::new().component(TextInput::make("c")))
                .render_schema_to_string(ctx)
        },
    );
    assert!(
        html.contains("style=\"--kxed-repeater-dot-color:#ffda80\""),
        "{html}"
    );
    assert_eq!(html.matches("kxed-repeater-dot\"").count(), 1, "{html}");
    assert_eq!(html.matches(">13/13<").count(), 2, "{html}");
}

#[test]
fn section_items_validate_header_fields_and_skip_hidden_body() {
    let providers = || {
        Repeater::make("providers")
            .section_items()
            .item_header(Schema::new().component(TextInput::make("mode").required()))
            .item_body_visible_when(Condition::field("mode").eq("on"))
            .schema(Schema::new().component(TextInput::make("name").required()))
    };
    let store = json!({"providers": [
        {"mode": "off", "name": ""},
        {"mode": "on", "name": ""},
        {"mode": "", "name": ""},
    ]});
    let errors = Validator::new().field(&providers()).run(&store);
    assert_eq!(
        errors.keys().collect::<Vec<_>>(),
        ["providers.1.name", "providers.2.mode"]
    );
    let submitted = Dehydrator::new().field(&providers()).apply(&store);
    assert_eq!(
        submitted,
        json!({"providers": [{"mode": "off"}, {"mode": "on", "name": ""}, {"mode": ""}]})
    );
}

/// 条目子字段的 required 与 disabled 同样在服务端逐条执行：绕过控件直接写 store 的值既躲不过校验，也进不了提交面。
#[test]
fn item_fields_are_validated_and_dehydrated_on_the_server() {
    let lines = || {
        Repeater::make("lines").schema(
            Schema::new()
                .component(TextInput::make("qty").required())
                .component(TextInput::make("unit_price").disabled()),
        )
    };
    let store =
        json!({"lines": [{"qty": "2", "unit_price": "0.01"}, {"qty": "", "unit_price": "9"}]});
    let errors = Validator::new().field(&lines()).run(&store);
    assert_eq!(errors.keys().collect::<Vec<_>>(), ["lines.1.qty"]);
    let submitted = Dehydrator::new().field(&lines()).apply(&store);
    assert_eq!(submitted, json!({"lines": [{"qty": "2"}, {"qty": ""}]}));
    assert!(
        Validator::new()
            .field(&lines().visible(false))
            .run(&store)
            .is_empty()
    );

    let table = Repeater::make("lines")
        .table([RepeaterColumn::new("Qty").component(TextInput::make("qty").required())]);
    let errors = Validator::new()
        .field(&table)
        .run(&json!({"lines": [{"qty": ""}]}));
    assert_eq!(errors.keys().collect::<Vec<_>>(), ["lines.0.qty"]);

    let emails = Repeater::make("emails").simple(|name: &str| TextInput::make(name).required());
    let errors = Validator::new()
        .field(&emails)
        .run(&json!({"emails": ["a@b.c", ""]}));
    assert_eq!(errors.keys().collect::<Vec<_>>(), ["emails.1"]);
}

#[test]
fn item_actions_render_in_stacked_table_and_simple_layouts_with_item_context() {
    use crate::sdui::Button;

    let make_action = || {
        Schema::new().component(
            Button::make(|ctx: &ClosureCtx<'_>| {
                ctx.get("name")
                    .and_then(serde_json::Value::as_str)
                    .map_or_else(|| "Ping".to_string(), |name| format!("Ping {name}"))
            })
            .action("ping"),
        )
    };

    let state = json!({"rows": [{"id": "1", "name": "Alpha"}, {"id": "2", "name": "Beta"}]});
    let stacked = strip_kx_anchors(&with_state(state.clone(), |ctx| {
        Repeater::make("rows")
            .schema(Schema::new().component(TextInput::make("name")))
            .item_actions(make_action())
            .render_schema_to_string(ctx)
    }));
    crate::sdui::csp_subset::assert_csp_subset(&stacked);
    assert!(stacked.contains("Ping Alpha"), "{stacked}");
    assert!(stacked.contains("Ping Beta"), "{stacked}");
    assert_eq!(stacked.matches("data-livecell-click=\"ping\"").count(), 2);

    let table = strip_kx_anchors(&with_state(state, |ctx| {
        Repeater::make("rows")
            .table([RepeaterColumn::new("Name").component(TextInput::make("name"))])
            .item_actions(make_action())
            .render_schema_to_string(ctx)
    }));
    crate::sdui::csp_subset::assert_csp_subset(&table);
    assert!(table.contains("Ping Alpha"), "{table}");
    assert!(table.contains("Ping Beta"), "{table}");
    assert_eq!(table.matches("data-livecell-click=\"ping\"").count(), 2);

    let simple = strip_kx_anchors(&with_state(json!({"tags": ["vip", "new"]}), |ctx| {
        let simple_action = Schema::new().component(
            Button::make(|ctx: &ClosureCtx<'_>| {
                ctx.get(ctx.scope())
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("tag")
                    .to_string()
            })
            .action("inspect"),
        );
        Repeater::make("tags")
            .simple(|name: &str| TextInput::make(name))
            .item_actions(simple_action)
            .render_schema_to_string(ctx)
    }));
    crate::sdui::csp_subset::assert_csp_subset(&simple);
    assert!(simple.contains(">vip</button>"), "{simple}");
    assert!(simple.contains(">new</button>"), "{simple}");
    assert_eq!(simple.matches("data-livecell-click=\"inspect\"").count(), 2);
}

#[test]
fn repeater_shell_links_to_its_field_label_with_group_role() {
    let html = members().label("Members").render_to_string();
    assert!(html.contains("id=\"members-label\""), "{html}");
    assert!(html.contains("aria-labelledby=\"members-label\""), "{html}");
    assert!(html.contains("role=\"group\""), "{html}");
}
