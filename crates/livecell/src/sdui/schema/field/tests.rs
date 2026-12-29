//! 字段通用外壳的合同：内容槽位次序、跨列变量、tooltip 的无障碍关联、复制按钮、状态钩子与星号开关。断言全部基于渲染出的 HTML 与公开 API。

use crate::sdui::schema::{ClosureCtx, Rule};
use crate::sdui::{RenderOperation, SchemaComponentExt, TextInput, Viewer};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// 带 field store 快照的渲染：store 有值时优先于 `value` 声明的 default。
fn render_with(state: Value, build: impl FnOnce(TextInput) -> TextInput) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, true);
    let html = build(TextInput::make("motto")).render_schema_to_string(&ctx);
    crate::sdui::csp_subset::assert_csp_subset(&html);
    html
}

fn render(build: impl FnOnce(TextInput) -> TextInput) -> String {
    render_with(json!({}), build)
}

/// HTML 里 `needle` 首次出现的位置，用于断言兄弟节点的先后次序。
fn at(html: &str, needle: &str) -> usize {
    html.find(needle)
        .unwrap_or_else(|| panic!("片段缺失：{needle}\n{html}"))
}

#[test]
fn the_eight_content_slots_render_around_label_and_control_with_inline_rows() {
    let html = render(|field| {
        field
            .label("Motto")
            .above_label("AL")
            .before_label("BL")
            .after_label("FL")
            .below_label("UL")
            .above_content("AC")
            .before_content("BC")
            .after_content("FC")
            .below_content("UC")
    });

    for (kind, text) in [
        ("above-label", "AL"),
        ("before-label", "BL"),
        ("after-label", "FL"),
        ("below-label", "UL"),
        ("above-content", "AC"),
        ("before-content", "BC"),
        ("after-content", "FC"),
        ("below-content", "UC"),
    ] {
        assert!(
            html.split(&format!("<div class=\"kxed-slot-{kind}\""))
                .skip(1)
                .any(|rest| rest.split_once('>').is_some_and(|(_, after)| {
                    after.starts_with(&format!("<!--kx:t-->{text}<!--/kx:t--></div>"))
                })),
            "{kind} 槽位内容渲染异常\n{html}"
        );
    }

    let order = [
        "AL",
        "kxed-field-label-row",
        "BL",
        "Motto",
        "FL",
        "UL",
        "AC",
        "kxed-field-content-row",
        "BC",
        "<input",
        "FC",
        "UC",
    ];
    let positions: Vec<usize> = order.iter().map(|needle| at(&html, needle)).collect();
    assert!(
        positions.windows(2).all(|pair| pair[0] < pair[1]),
        "槽位次序错误：{positions:?}\n{html}"
    );
}

#[test]
fn an_unlabelled_control_still_gets_a_label_derived_from_its_name() {
    let derived = render_with(json!({}), |_| TextInput::make("first_name"));
    assert!(
        derived.contains(
            "<label id=\"first_name-label\" class=\"kxed-label kxed-sr-only\" for=\"first_name\""
        ),
        "{derived}"
    );
    assert!(
        derived.contains("><!--kx:t-->First name<!--/kx:t-->"),
        "{derived}"
    );
    assert!(derived.contains("id=\"first_name\""), "{derived}");

    let visible = render(|field| field.label("Motto"));
    assert!(
        visible.contains("<label id=\"motto-label\" class=\"kxed-label\" for=\"motto\""),
        "{visible}"
    );
    assert!(
        visible.contains("><!--kx:t-->Motto<!--/kx:t-->"),
        "{visible}"
    );

    let opted_out = render(|field| field.label(""));
    assert!(!opted_out.contains("<label"), "{opted_out}");
}

#[test]
fn a_field_without_slots_renders_no_slot_wrappers_at_all() {
    let html = render(|field| field.label("Motto"));
    assert!(!html.contains("kxed-slot-"), "{html}");
    assert!(!html.contains("kxed-field-label-row"), "{html}");
    assert!(!html.contains("kxed-field-content-row"), "{html}");

    let empty_slots = render(|field| {
        field
            .label("Motto")
            .before_label(Option::<&str>::None)
            .after_label(Option::<&str>::None)
            .before_content(Option::<&str>::None)
            .after_content(Option::<&str>::None)
    });
    assert!(!empty_slots.contains("kxed-slot-"), "{empty_slots}");
    assert!(
        !empty_slots.contains("kxed-field-label-row"),
        "{empty_slots}"
    );
    assert!(
        !empty_slots.contains("kxed-field-content-row"),
        "{empty_slots}"
    );
}

#[test]
fn column_span_reaches_the_wrapper_as_responsive_custom_properties() {
    let html = render(|field| {
        field
            .column_span(2u16)
            .column_span_sm(3u16)
            .column_span_md(|_: &ClosureCtx| 4u16)
            .column_span_lg(6u16)
    });
    assert!(
        html.contains("style=\"--kxed-span:2;--kxed-span-sm:3;--kxed-span-md:4;--kxed-span-lg:6\""),
        "{html}"
    );
    // 断点由 CSS 决定，服务端不写 grid-column，否则行内声明会压过断点规则。
    assert!(!html.contains("grid-column"), "{html}");

    let plain = render(|field| field);
    assert!(!plain.contains("--kxed-span"), "{plain}");

    let full = render(|field| field.column_span_full());
    assert!(full.contains("style=\"--kxed-span-full:1 / -1\""), "{full}");
    assert!(!full.contains("--kxed-span:"), "{full}");

    let overridden = render(|field| field.column_span_full().column_span(2u16));
    assert!(
        overridden.contains("style=\"--kxed-span:2\"") && !overridden.contains("--kxed-span-full"),
        "{overridden}"
    );
}

#[test]
fn extra_attribute_style_and_class_join_the_framework_values() {
    let html = render(|field| {
        field
            .column_span_full()
            .extra_attribute("style", "color:red")
            .extra_attribute("class", "own")
    });
    assert!(
        html.contains("style=\"--kxed-span-full:1 / -1;color:red\""),
        "{html}"
    );
    assert!(html.contains("class=\"own kxed-field\""), "{html}");

    // 控件上的框架声明写在调用方之后，仍要排在前面。
    let textarea = crate::sdui::Textarea::make("note")
        .autosize()
        .min_rows(2u16)
        .extra_input_attribute("style", "color:red");
    let errors = BTreeMap::new();
    let state = json!({});
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, true);
    let html = textarea.render_schema_to_string(&ctx);
    assert!(
        html.contains("style=\"--kxed-textarea-min-rows: 2;color:red\""),
        "{html}"
    );
}

#[test]
fn tooltip_joins_the_describedby_list_instead_of_replacing_it() {
    let html = render(|field| {
        field
            .label("Motto")
            .helper_text("Keep it short")
            .tooltip("Shown on the profile card")
    });
    assert!(!html.contains(" title="), "{html}");
    assert!(
        html.contains("aria-describedby=\"motto-helper kxed-tooltip-field-motto\""),
        "{html}"
    );
    assert!(html.contains("id=\"kxed-tooltip-field-motto\""), "{html}");
    assert!(
        html.contains("role=\"tooltip\" data-placement=\"top\""),
        "{html}"
    );
    assert!(
        html.contains("<span class=\"kxed-tooltip-arrow\" aria-hidden=\"true\"></span>"),
        "{html}"
    );
    assert!(
        html.contains("<!--kx:t-->Shown on the profile card<!--/kx:t-->"),
        "{html}"
    );
    assert!(html.contains("class=\"kxed-field-tooltip\""), "{html}");
    assert!(html.contains("aria-label=\"More information\""), "{html}");

    let with_error = render(|field| {
        field
            .helper_text("Keep it short")
            .tooltip("Hint")
            .error("Too long")
    });
    assert!(
        with_error
            .contains("aria-describedby=\"motto-error motto-helper kxed-tooltip-field-motto\""),
        "{with_error}"
    );
}

#[test]
fn copyable_fields_expose_the_rendered_value_and_stay_silent_when_empty() {
    let html = render_with(json!({"motto": "ship it"}), |field| {
        field.copyable().copy_label("Copy motto")
    });
    assert!(
        html.contains("data-kxed-copy-button"),
        "复制按钮缺失\n{html}"
    );
    assert!(html.contains("data-livecell-copy=\"ship it\""), "{html}");
    assert!(html.contains("aria-label=\"Copy motto\""), "{html}");

    let empty = render(|field| field.copyable());
    assert!(!empty.contains("data-kxed-copy-button"), "{empty}");

    let named = render_with(json!({"motto": "ship it"}), |field| field.copyable());
    assert!(named.contains("aria-label=\"Copy: Motto\""), "{named}");

    // 复制键是输入框外框里、控件之后的右侧 section。
    let at = |needle: &str| {
        html.find(needle)
            .unwrap_or_else(|| panic!("{needle} missing\n{html}"))
    };
    assert!(
        at("kxed-input-wrap") < at("<input") && at("<input") < at("kxed-affix-action"),
        "{html}"
    );
    assert!(
        at("kxed-affix-action") < at("data-kxed-copy-button"),
        "{html}"
    );
}

#[test]
fn format_state_using_also_formats_a_value_that_came_from_the_store() {
    let stored = render_with(json!({"motto": "ship it"}), |field| {
        field
            .value("default motto")
            .format_state_using(|ctx: &ClosureCtx| ctx.state().unwrap_or_default().to_uppercase())
    });
    assert!(stored.contains("value=\"SHIP IT\""), "{stored}");

    let defaulted = render(|field| {
        field
            .value("default motto")
            .format_state_using(|ctx: &ClosureCtx| ctx.state().unwrap_or_default().to_uppercase())
    });
    assert!(defaulted.contains("value=\"DEFAULT MOTTO\""), "{defaulted}");
}

#[test]
fn after_state_hydrated_runs_before_formatting_and_before_the_rules_see_the_value() {
    let html = render_with(json!({"motto": "  ship it  "}), |field| {
        field
            .after_state_hydrated(|ctx: &ClosureCtx| {
                ctx.state().unwrap_or_default().trim().to_string()
            })
            .format_state_using(|ctx: &ClosureCtx| format!("[{}]", ctx.state().unwrap_or_default()))
    });
    assert!(html.contains("value=\"[ship it]\""), "{html}");
}

#[test]
fn marking_a_field_required_is_independent_from_the_required_attribute() {
    let starred = render(|field| field.label("Motto").mark_as_required());
    // 星号排在 label 文字左侧，显示成「* Motto」。
    let mark = starred.find("* </span>").expect("mark");
    let text = starred.find("Motto<").expect("label text");
    assert!(mark < text, "{starred}");
    assert!(!starred.contains(" required"), "{starred}");

    let silent = render(|field| {
        field
            .label("Motto")
            .required()
            .mark_as_required_if(|_: &ClosureCtx| false)
    });
    assert!(!silent.contains("kxed-required"), "{silent}");
    assert!(silent.contains(" required"), "{silent}");

    // 隐含必填的规则也点亮星号，作者不必再写一次 required。
    let implied = render(|field| field.label("Motto").rule(Rule::required()));
    assert!(implied.contains("class=\"kxed-required\""), "{implied}");
    assert!(implied.contains("aria-required=\"true\""), "{implied}");
}

#[test]
fn autofocus_and_hidden_are_decided_at_render_time() {
    let focused = render(|field| field.autofocus());
    assert!(focused.contains(" autofocus"), "{focused}");

    let conditional = render(|field| field.autofocus_if(|_: &ClosureCtx| false));
    assert!(!conditional.contains("autofocus"), "{conditional}");

    let hidden = render(|field| field.label("Motto").hidden());
    assert!(hidden.is_empty(), "hidden 字段必须整棵不渲染：{hidden}");
}

#[test]
fn a_disabled_control_carries_no_restore_marker_and_leaves_the_submission_surface() {
    let live = render_with(json!({"motto": "ship it"}), |field| field.live());
    assert!(
        live.contains("data-livecell-restore=\"field:motto\""),
        "{live}"
    );

    let disabled = render_with(json!({"motto": "ship it"}), |field| field.live().disabled());
    assert!(disabled.contains(" disabled"), "{disabled}");
    assert!(!disabled.contains("data-livecell-restore"), "{disabled}");

    let value = json!("ship it");
    let errors = BTreeMap::new();
    let state = json!({});
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Event, false);
    let locked = TextInput::make("motto").disabled();
    assert_eq!(
        crate::sdui::AsField::as_field(&locked).dehydrated(Some(&value), &ctx),
        None,
        "disabled 字段默认不进提交面"
    );
    let opted_in = TextInput::make("motto").disabled().saved(true);
    assert_eq!(
        crate::sdui::AsField::as_field(&opted_in).dehydrated(Some(&value), &ctx),
        Some(value.clone()),
        "saved(true) 是显式逃生口"
    );
}

/// 非 live 字段的值随动作批次提交，浏览器靠 `data-livecell-bind` 找到控件，所以它不随 recovery 开关变化；敏感字段同样要提交，live 字段已经逐键回传，disabled 字段不进提交面。
#[test]
fn a_non_live_control_carries_its_submit_binding_with_recovery_on_and_off() {
    for restore in [false, true] {
        let errors = BTreeMap::new();
        let state = json!({});
        let viewer = Viewer::anonymous();
        let ctx =
            ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, restore);
        let html = |field: TextInput| field.render_schema_to_string(&ctx);
        let plain = html(TextInput::make("motto"));
        assert!(
            plain.contains("data-livecell-bind=\"field:motto\""),
            "{plain}"
        );
        assert_eq!(plain.contains("data-livecell-restore"), restore, "{plain}");
        let secret = html(TextInput::make("motto").password());
        assert!(
            secret.contains("data-livecell-bind=\"field:motto\""),
            "{secret}"
        );
        assert!(!secret.contains("data-livecell-restore"), "{secret}");
        let live = html(TextInput::make("motto").live());
        assert!(!live.contains("data-livecell-bind"), "{live}");
        let disabled = html(TextInput::make("motto").disabled());
        assert!(!disabled.contains("data-livecell-bind"), "{disabled}");
    }
}

#[test]
fn live_via_emits_transport_override_attribute() {
    let ws = render_with(json!({"motto": "hi"}), |field| {
        field.live_via(crate::CommandTransport::Websocket)
    });
    assert!(ws.contains("data-livecell-model=\"field:motto\""), "{ws}");
    assert!(ws.contains("data-livecell-transport=\"websocket\""), "{ws}");

    let post = render_with(json!({"motto": "hi"}), |field| {
        field.live_via(crate::CommandTransport::Http)
    });
    assert!(
        post.contains("data-livecell-model=\"field:motto\""),
        "{post}"
    );
    assert!(post.contains("data-livecell-transport=\"post\""), "{post}");
}
