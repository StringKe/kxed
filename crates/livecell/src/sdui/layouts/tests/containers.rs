use super::render_ctx;
use crate::sdui::Size;
use crate::sdui::layouts::{FlexAlign, FlexJustify, FusedGroup, Grid, Group, Section, Stack};
use crate::sdui::schema::SchemaComponentExt;
use crate::sdui::store::{FieldApply, apply_field_operation};
use crate::sdui::{ComponentEvent, ComponentOperation, Schema, TextInput, Viewer};
use serde_json::json;
use std::collections::BTreeMap;

#[test]
fn group_keeps_schema_nodes_and_visibility_until_render() {
    let visible = Group::make()
        .schema(Schema::new().component(TextInput::make("name").required()))
        .render_to_string();
    assert!(visible.contains("class=\"kxed-group\""));
    assert!(visible.contains("name=\"name\""));
    assert!(!visible.contains("style="), "{visible}");
    assert_eq!(Group::make().visible(false).render_to_string(), "");
}

#[test]
fn group_title_and_max_width_render_and_reject_unsafe_lengths() {
    let html = Group::make()
        .title("a \"hint\"")
        .max_width("24rem")
        .render_to_string();
    assert!(html.contains("title=\"a &quot;hint&quot;\""), "{html}");
    assert!(html.contains("max-width:24rem"), "{html}");
    let bad = Group::make().max_width("1px;color:red").render_to_string();
    assert!(!bad.contains("max-width"), "{bad}");
}

#[test]
fn group_and_stack_write_only_the_options_that_leave_the_mantine_defaults() {
    let group = Group::make()
        .gap(Size::Xs)
        .justify(FlexJustify::SpaceBetween)
        .nowrap()
        .grow()
        .render_to_string();
    assert!(
        group.contains("--kxed-group-gap:var(--kxed-spacing-xs)"),
        "{group}"
    );
    assert!(
        group.contains("--kxed-group-justify:space-between"),
        "{group}"
    );
    assert!(group.contains("--kxed-group-wrap:nowrap"), "{group}");
    assert!(group.contains("data-grow"), "{group}");

    let stack = Stack::make()
        .gap(Size::CompactLg)
        .align(FlexAlign::Center)
        .render_to_string();
    assert!(stack.contains("class=\"kxed-stack\""), "{stack}");
    assert!(
        stack.contains("--kxed-stack-gap:var(--kxed-spacing-lg)"),
        "{stack}"
    );
    assert!(stack.contains("--kxed-stack-align:center"), "{stack}");
    assert!(!stack.contains("data-grow"), "{stack}");
    assert_eq!(Stack::make().hidden().render_to_string(), "");
}

#[test]
fn grid_writes_every_breakpoint_as_a_custom_property_and_never_a_class() {
    let html = Grid::make(1u8)
        .columns_sm(2u8)
        .columns_md(3u8)
        .columns_lg(4u8)
        .column_span(2u16)
        .render_to_string();
    assert!(html.contains("--kxed-cols:1"));
    assert!(html.contains("--kxed-cols-sm:2"));
    assert!(html.contains("--kxed-cols-md:3"));
    assert!(html.contains("--kxed-cols-lg:4"));
    assert!(html.contains("--kxed-span:2"));
    assert!(!html.contains("kxed-cols-2"));
}

#[test]
fn plain_section_keeps_its_static_shell_and_gains_layout_modifiers() {
    let html = crate::sdui::strip_kx_anchors(
        &Section::make("Profile")
            .description("Account")
            .compact()
            .schema(Schema::new().component(TextInput::make("name")))
            .render_to_string(),
    );
    assert!(html.starts_with(
        "<section class=\"kxed-section kxed-section-compact\" data-kxed-surface=\"auto\""
    ));
    assert!(!html.contains("kxed-section-description"), "{html}");
    assert!(
        html.contains("<div class=\"kxed-section-title\"><h2>Profile</h2>"),
        "{html}"
    );
    assert!(html.contains("class=\"kxed-field-tooltip\""), "{html}");
    assert!(html.contains("Account"), "{html}");
    assert!(!html.contains("<details"));
    let inline = crate::sdui::strip_kx_anchors(
        &Section::make("Profile")
            .description("Account")
            .description_inline()
            .render_to_string(),
    );
    assert!(
        inline.contains("<p class=\"kxed-section-description\">Account</p>"),
        "{inline}"
    );
    assert!(!inline.contains("kxed-field-tooltip"), "{inline}");
    assert_eq!(
        Section::make("Hidden")
            .visible(false)
            .schema(Schema::new().component(TextInput::make("secret")))
            .render_to_string(),
        ""
    );
    assert_eq!(Section::make("Hidden").hidden().render_to_string(), "");
}

#[test]
fn without_heading_drops_h2_and_an_empty_header_but_keeps_collapsible_summary() {
    let bare = Section::make("Profile")
        .without_heading()
        .render_to_string();
    assert!(
        !bare.contains("<h2") && !bare.contains("kxed-section-header"),
        "{bare}"
    );

    let described = Section::make("Profile")
        .without_heading()
        .description("Account")
        .render_to_string();
    assert!(!described.contains("<h2"), "{described}");
    assert!(described.contains("kxed-section-header"), "{described}");
    assert!(described.contains("Account"), "{described}");

    let collapsible = Section::make("Profile")
        .without_heading()
        .collapsible()
        .render_to_string();
    assert!(
        collapsible.contains("<h2") && collapsible.contains("<summary"),
        "{collapsible}"
    );
    assert!(collapsible.contains("section:Profile"), "{collapsible}");
}

#[test]
fn collapsible_section_survives_morph_by_keeping_open_state_in_the_field_store() {
    let closed = Section::make("Billing details")
        .description("Cards")
        .collapsible()
        .render_to_string();
    assert!(closed.contains(
        "<details class=\"kxed-section kxed-section-collapsible\" data-kxed-surface=\"auto\""
    ));
    assert!(closed.contains("data-livecell-key=\"section:Billing_details\""));
    assert!(closed.contains("x-on:toggle=\"$set(&#39;$section.Billing_details&#39;, $el.open)\""));
    assert!(closed.contains("data-kxed-fold=\"$section.Billing_details\""));
    assert!(closed.contains("<summary class=\"kxed-section-header kxed-section-toggle\""));
    assert!(
        crate::sdui::strip_kx_anchors(&closed)
            .contains("<span class=\"kxed-section-description\">Cards</span>")
    );
    assert!(closed.contains(" open "));

    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let state = json!({"$section": {"billing": false}});
    let ctx = render_ctx(&errors, &state, &viewer);
    let stored = Section::make("Billing details")
        .key("billing")
        .collapsible()
        .render_schema_to_string(&ctx);
    assert!(stored.contains("$set(&#39;$section.billing&#39;"));
    assert!(!stored.contains(" open "));
}

/// 折叠开关经 `$set` 写回 field store 再由下一次渲染读回。年份这类纯数字标题也要走通这一圈，并且不能把同页其他分节的状态一起弄丢。
#[test]
fn numeric_section_keys_round_trip_their_open_state_through_the_field_store() {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let render = |store: &serde_json::Value, heading: &str| {
        let ctx = render_ctx(&errors, store, &viewer);
        Section::make(heading)
            .collapsible()
            .render_schema_to_string(&ctx)
    };
    let mut store = json!({});
    for heading in ["2024", "Billing"] {
        let html = render(&store, heading);
        let path = html
            .split("$set(&#39;")
            .nth(1)
            .and_then(|rest| rest.split("&#39;").next())
            .expect("section toggle path")
            .to_string();
        let event = ComponentEvent {
            target: format!("field:{path}"),
            payload: json!({"value": false}),
            operation: ComponentOperation::Update {
                value: json!(false),
            },
        };
        assert_eq!(
            apply_field_operation(&mut store, &event),
            FieldApply::Written
        );
    }
    for heading in ["2024", "Billing"] {
        assert!(
            !render(&store, heading).contains(" open "),
            "{heading}: {store}"
        );
    }
}

#[test]
fn collapsed_section_opens_again_when_the_store_says_so() {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let state = json!({"$section": {"notes": true}});
    let ctx = render_ctx(&errors, &state, &viewer);
    let html = Section::make("Notes")
        .key("notes")
        .collapsed()
        .render_schema_to_string(&ctx);
    assert!(html.contains(" open "));
}

#[test]
fn fused_group_only_adds_a_wrapper_and_never_touches_its_children() {
    let html = FusedGroup::make()
        .label("Amount")
        .column_span(2u16)
        .schema(Schema::new().component(TextInput::make("amount")))
        .render_to_string();
    assert!(html.contains("class=\"kxed-fused-group\""));
    assert!(html.contains("role=\"group\""));
    assert!(html.contains("aria-label=\"Amount\""));
    assert!(html.contains("--kxed-span:2"));
    assert!(html.contains("class=\"kxed-field\""));
    assert_eq!(FusedGroup::make().visible(false).render_to_string(), "");
}

#[test]
fn layout_containers_support_column_span_full() {
    let section = Section::make("Summary")
        .column_span_full()
        .render_to_string();
    assert!(
        section.contains("style=\"--kxed-span-full:1 / -1\""),
        "{section}"
    );

    let grid = Grid::make(2u8).column_span_full().render_to_string();
    assert!(
        grid.contains("--kxed-cols:2;--kxed-span-full:1 / -1"),
        "{grid}"
    );
}

#[test]
fn layout_css_isolates_modal_and_drawer_grids_to_container_width_and_supports_full_span() {
    let css = include_str!("../../../../assets/layout.css");
    assert!(
        css.contains("@property --kxed-span-full"),
        "layout.css 必须注册非继承自定义属性 --kxed-span-full"
    );
    assert!(
        css.contains("grid-column: var(--kxed-span-full, span var(--kxed-span, 1));"),
        "layout.css 必须消费 --kxed-span-full 作为父级整行跨度"
    );
    assert!(
        css.contains(".kxed-modal-body,\n.kxed-drawer-body {\n  container: kxed / inline-size;\n}"),
        "弹窗与抽屉正文区必须作为 kxed 尺寸容器，内部栅格只服从容器可用宽度"
    );

    let last_media = css
        .rfind("@media (width < 36rem)")
        .expect("media narrow rule");
    let container_lt_48 = css
        .find("@container kxed (width < 48rem)")
        .expect("container < 48rem fallback");
    let container_ge_48 = css
        .find("@container kxed (width >= 48rem)")
        .expect("container >= 48rem");
    let container_ge_62 = css
        .find("@container kxed (width >= 62rem)")
        .expect("container >= 62rem");
    let container_ge_75 = css
        .find("@container kxed (width >= 75rem)")
        .expect("container >= 75rem");
    let container_lt_36 = css
        .find("@container kxed (width < 36rem)")
        .expect("container < 36rem narrow rule");
    assert!(
        last_media < container_lt_48
            && container_lt_48 < container_ge_48
            && container_ge_48 < container_ge_62
            && container_ge_62 < container_ge_75
            && container_ge_75 < container_lt_36,
        "容器查询必须排在视口 @media 之后并完整覆盖 <48rem / >=48rem / >=62rem / >=75rem / <36rem，防止外层视口规则挤窄窄弹窗/抽屉内栅格"
    );
}

#[test]
fn fieldset_skips_empty_legend_and_group_stack_support_children_and_fused_conditions() {
    let fieldset = crate::sdui::layouts::Fieldset::make("")
        .child(TextInput::make("a"))
        .render_to_string();
    assert!(!fieldset.contains("<legend>"), "{fieldset}");

    let group = Group::make()
        .child(TextInput::make("first"))
        .children([crate::sdui::SchemaNode::component(TextInput::make(
            "second",
        ))])
        .render_to_string();
    assert!(
        group.contains("name=\"first\"") && group.contains("name=\"second\""),
        "{group}"
    );

    let stack = Stack::make()
        .child(TextInput::make("top"))
        .children([crate::sdui::SchemaNode::component(TextInput::make(
            "bottom",
        ))])
        .render_to_string();
    assert!(
        stack.contains("name=\"top\"") && stack.contains("name=\"bottom\""),
        "{stack}"
    );

    let fused = FusedGroup::make()
        .visible_when(crate::sdui::Condition::field("enable_fused").checked())
        .child(TextInput::make("code").required());
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let state = json!({"enable_fused": false});
    let html = fused.render_schema_to_string(&render_ctx(&errors, &state, &viewer));
    assert!(html.contains("x-show=\""), "{html}");
    assert!(html.contains("display:none"), "{html}");
    let schema = Schema::new().component(fused);
    assert!(
        crate::sdui::Validator::from_schema(schema)
            .run(&json!({"enable_fused": false, "code": ""}))
            .is_empty()
    );
}

#[test]
fn section_collapsed_if_false_stays_static_and_empty_header_slots_are_omitted() {
    let static_html = Section::make("Profile")
        .collapsed_if(false)
        .render_to_string();
    assert!(static_html.contains("<section "), "{static_html}");
    assert!(!static_html.contains("<details "), "{static_html}");

    let collapsed_html = Section::make("Profile")
        .collapsed_if(true)
        .render_to_string();
    assert!(collapsed_html.contains("<details "), "{collapsed_html}");

    let empty_header = Section::make("")
        .description("")
        .header(TextInput::make("h1").visible(false))
        .header_actions(TextInput::make("h2").visible(false))
        .child(TextInput::make("body_field"))
        .render_to_string();
    assert!(
        !empty_header.contains("kxed-section-header"),
        "{empty_header}"
    );
    assert!(
        !empty_header.contains("kxed-section-suffix"),
        "{empty_header}"
    );
    assert!(
        empty_header.contains("name=\"body_field\""),
        "{empty_header}"
    );
}
