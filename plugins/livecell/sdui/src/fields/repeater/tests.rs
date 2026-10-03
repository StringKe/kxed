use super::{Repeater, RepeaterColumn, RepeaterItem};
use crate::schema::{AsField, ClosureCtx};
use crate::table::ColumnAlign;
use crate::{Dehydrator, RenderOperation, Schema, TextInput, Validator, Viewer};
use serde_json::json;
use std::collections::BTreeMap;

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
fn collapsible_items_toggle_local_alpine_state_only() {
    let html = members().collapsed().render().into_string();
    assert!(html.contains("x-data=\"{open:false}\""), "{html}");
    assert!(html.contains("class=\"kxed-repeater-toggle\""), "{html}");
    assert!(html.contains("class=\"kxed-repeater-body\""), "{html}");
    assert!(html.contains("x-show=\"open\""), "{html}");
    assert!(
        !html.contains("data-livecell-click=\"$field.collapse\""),
        "{html}"
    );

    let plain = members().render().into_string();
    assert!(!plain.contains("x-show=\"open\""), "{plain}");
    assert!(!plain.contains("kxed-repeater-body"), "{plain}");
}

#[test]
fn item_count_bounds_remove_the_buttons_that_would_break_them() {
    let capped = members().max_items(2).render().into_string();
    assert!(
        !capped.contains("data-livecell-click=\"$field.add\""),
        "{capped}"
    );

    let floored = members().min_items(2).render().into_string();
    assert!(!floored.contains("aria-label=\"Remove\""), "{floored}");
    assert!(floored.contains("aria-label=\"Move down\""), "{floored}");

    let fixed = members().reorderable(false).render().into_string();
    assert!(!fixed.contains("aria-label=\"Move down\""), "{fixed}");
    assert!(fixed.contains("aria-label=\"Remove\""), "{fixed}");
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
    assert_eq!(short, "The members field must have at least 2 items.");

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
    assert_eq!(long, "The members field must not have more than 1 items.");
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
                .render_with_context(ctx)
                .into_string()
        },
    );
    let clone = "aria-label=\"Clone\" data-livecell-click=\"$field.duplicate\" data-livecell-params=\"[&quot;members&quot;,0,{&quot;id&quot;:&quot;7&quot;}]\"";
    assert!(html.contains(clone), "{html}");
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
                .render_with_context(ctx)
                .into_string()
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
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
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
            members.render_with_context(ctx).into_string()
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

#[test]
fn item_label_falls_back_to_content_and_stays_per_item() {
    let html = with_state(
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
                .render_with_context(ctx)
                .into_string()
        },
    );
    assert!(
        html.contains("class=\"kxed-repeater-label\">a@b.c<"),
        "{html}"
    );
    assert!(
        html.contains("class=\"kxed-repeater-label\">d@e.f<"),
        "{html}"
    );
}

#[test]
fn table_mode_swaps_the_dom_and_keeps_item_scoped_field_names() {
    let html = with_state(json!({"rows": [{"id": "1"}]}), |ctx: &ClosureCtx<'_>| {
        Repeater::make("rows")
            .table([
                RepeaterColumn::new("Email")
                    .component(TextInput::make("email").live())
                    .width_percent(60)
                    .mark_as_required(),
                RepeaterColumn::new("Role")
                    .component(TextInput::make("role"))
                    .align(ColumnAlign::End),
            ])
            .render_with_context(ctx)
            .into_string()
    });
    assert!(
        html.contains("class=\"kxed-repeater kxed-repeater-table\""),
        "{html}"
    );
    assert!(
        html.contains("<thead>") && html.contains("<tbody>"),
        "{html}"
    );
    assert!(html.contains("style=\"width:60%\""), "{html}");
    assert!(html.contains("style=\"text-align:end\""), "{html}");
    assert!(html.contains("class=\"kxed-required\""), "{html}");
    assert!(
        html.contains("data-livecell-model=\"field:rows.@1.email\""),
        "{html}"
    );
    assert!(html.contains("name=\"rows.0.role\""), "{html}");
}

#[test]
fn simple_mode_binds_controls_straight_to_array_indexes() {
    let html = with_state(
        json!({"emails": ["a@b.c", "d@e.f"]}),
        |ctx: &ClosureCtx<'_>| {
            Repeater::make("emails")
                .simple(|name: &str| TextInput::make(name).live())
                .render_with_context(ctx)
                .into_string()
        },
    );
    assert!(
        html.contains("class=\"kxed-repeater kxed-repeater-simple\""),
        "{html}"
    );
    assert!(
        html.contains("data-livecell-model=\"field:emails.0\""),
        "{html}"
    );
    assert!(
        html.contains("data-livecell-model=\"field:emails.1\""),
        "{html}"
    );
    assert!(html.contains("value=\"d@e.f\""), "{html}");
    assert!(
        html.contains("data-livecell-params=\"[&quot;emails&quot;,null]\""),
        "{html}"
    );
    assert!(!html.contains("aria-label=\"Clone\""), "{html}");
}

#[test]
fn table_mode_gives_every_column_a_header_and_every_record_a_row() {
    let html = with_state(
        json!({"rows": [{"id": "1"}, {"id": "2"}]}),
        |ctx: &ClosureCtx<'_>| {
            Repeater::make("rows")
                .table([
                    RepeaterColumn::new("Email").component(TextInput::make("email")),
                    RepeaterColumn::new("Role").component(TextInput::make("role")),
                ])
                .render_with_context(ctx)
                .into_string()
        },
    );
    // 数据列的 <th> 只带 scope，动作列那一列另有 class，因此这条计数只落在声明的列上。
    assert_eq!(html.matches("<th scope=\"col\">").count(), 2, "{html}");
    assert!(html.contains("kxed-sr-only\">Actions<"), "{html}");
    assert_eq!(
        html.matches("class=\"kxed-repeater-row\"").count(),
        2,
        "{html}"
    );
    assert!(html.contains("name=\"rows.0.email\""), "{html}");
    assert!(html.contains("name=\"rows.1.role\""), "{html}");
    assert!(!html.contains("kxed-repeater-body"), "{html}");
}

#[test]
fn simple_mode_keeps_scalar_items_out_of_the_block_shape() {
    let html = with_state(json!({"emails": ["a@b.c"]}), |ctx: &ClosureCtx<'_>| {
        Repeater::make("emails")
            .simple(|name: &str| TextInput::make(name))
            .render_with_context(ctx)
            .into_string()
    });
    assert!(
        html.contains("class=\"kxed-repeater-simple-item\""),
        "{html}"
    );
    assert!(html.contains("name=\"emails.0\""), "{html}");
    assert!(!html.contains("name=\"emails.0.\""), "{html}");
    assert!(html.contains("aria-label=\"Remove\""), "{html}");
}

/// 条目子字段的 required 与 disabled 同样在服务端逐条执行：绕过控件直接写 store 的值
/// 既躲不过校验，也进不了提交面。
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
    assert!(Validator::new()
        .field(&lines().visible(false))
        .run(&store)
        .is_empty());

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
