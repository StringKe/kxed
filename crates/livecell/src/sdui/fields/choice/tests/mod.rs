//! 选项类字段的合同：分组、描述、服务端截断、转义出口、多列排布、布尔取值归一与开关两端装饰。

use crate::sdui::schema::ClosureCtx;

pub(super) fn strip_kx_anchors(html: &str) -> String {
    let mut no_comments = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(pos) = rest.find("<!--") {
        no_comments.push_str(&rest[..pos]);
        let after = &rest[pos + 4..];
        if after.starts_with("kx:") || after.starts_with("/kx:") {
            if let Some(end) = after.find("-->") {
                rest = &after[end + 3..];
                continue;
            }
        }
        no_comments.push_str("<!--");
        rest = after;
    }
    no_comments.push_str(rest);
    let mut out = String::with_capacity(no_comments.len());
    let mut rest = no_comments.as_str();
    while let Some(pos) = rest.find(" data-kx-s=\"") {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + " data-kx-s=\"".len()..];
        if let Some(end) = after.find('"') {
            let val = &after[..end];
            if !val.is_empty() && val.bytes().all(|b| b.is_ascii_digit() || b == b',') {
                rest = &after[end + 1..];
                continue;
            }
        }
        out.push_str(" data-kx-s=\"");
        rest = after;
    }
    out.push_str(rest);
    out
}
use crate::sdui::{
    RenderOperation, SchemaComponent, SchemaComponentExt, Select, SelectOption, Viewer,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

mod controls;
mod optimistic;
mod search;
mod stored;

pub(super) fn render(state: Value, component: impl SchemaComponent) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    component.render_schema_to_string(&ctx)
}

#[test]
fn plain_select_folds_adjacent_groups_and_renders_descriptions_without_native_select() {
    let html = strip_kx_anchors(&render(
        json!({}),
        Select::make("city").options([
            SelectOption::new("dxb", "Dubai")
                .group("UAE")
                .description("Emirate"),
            SelectOption::new("auh", "Abu Dhabi").group("UAE"),
            SelectOption::new("lon", "London").group("UK"),
            SelectOption::new("etc", "Elsewhere"),
        ]),
    ));

    assert!(!html.contains("<select"), "{html}");
    assert!(!html.contains("<optgroup"), "{html}");
    assert!(!html.contains("type=\"search\""), "{html}");
    assert!(html.contains("role=\"combobox\""), "{html}");
    assert!(html.contains("role=\"listbox\""), "{html}");
    assert_eq!(
        html.matches("class=\"kxed-select-group\"").count(),
        2,
        "{html}"
    );
    assert!(html.contains("aria-label=\"UAE\""), "{html}");
    assert!(html.contains("aria-label=\"UK\""), "{html}");
    assert!(
        html.contains("kxed-option-description\">Emirate</span>"),
        "{html}"
    );
    assert!(
        html.find("Elsewhere") > html.find("aria-label=\"UK\""),
        "未分组的选项应该排在已关闭的分组之后\n{html}"
    );
}

#[test]
fn options_limit_truncates_before_the_markup_is_built() {
    let html = render(
        json!({}),
        Select::make("city")
            .options(
                (0..5).map(|index| SelectOption::new(format!("c{index}"), format!("City {index}"))),
            )
            .options_limit(2usize),
    );

    assert!(html.contains("City 0") && html.contains("City 1"), "{html}");
    assert!(!html.contains("City 2"), "{html}");
}

#[test]
fn searchable_select_renders_group_sections_that_hide_with_their_options() {
    let html = render(
        json!({}),
        Select::make("city")
            .options([
                SelectOption::new("dxb", "Dubai")
                    .group("UAE")
                    .description("Emirate"),
                SelectOption::new("lon", "London").group("UK"),
            ])
            .searchable(),
    );

    assert!(html.contains("class=\"kxed-select-group\""), "{html}");
    assert!(html.contains("kxed-select-group-label"), "{html}");
    assert!(html.contains("kxed-option-description"), "{html}");
    assert!(
        html.contains("&quot;Dubai&quot;.toLowerCase().includes(search.toLowerCase())"),
        "{html}"
    );
}

#[test]
fn searchable_select_names_its_listbox_after_the_field_label() {
    let options = || [SelectOption::new("open", "Open")];
    let labelled = strip_kx_anchors(&render(
        json!({}),
        Select::make("status")
            .label("Status")
            .options(options())
            .searchable(),
    ));
    let label = "<label id=\"status-label\" class=\"kxed-label\" for=\"status\">Status</label>";
    assert!(labelled.contains(label), "{labelled}");
    let list = "class=\"kxed-select-list\" role=\"listbox\" aria-labelledby=\"status-label\"";
    assert!(labelled.contains(list), "{labelled}");

    let derived = strip_kx_anchors(&render(
        json!({}),
        Select::make("status").options(options()).searchable(),
    ));
    let hidden = "<label id=\"status-label\" class=\"kxed-label kxed-sr-only\" for=\"status\">";
    assert!(derived.contains(hidden), "{derived}");
    assert!(derived.contains(list), "{derived}");
}

#[test]
fn option_labels_stay_escaped_until_option_html_is_asked_for_and_then_are_sanitized() {
    let label = "<strong>Dubai</strong><b onclick=\"alert(1)\">!</b><script>alert(2)</script>";
    let escaped = render(
        json!({}),
        Select::make("city")
            .options([SelectOption::new("dxb", label)])
            .searchable(),
    );
    assert!(
        escaped.contains("&lt;strong&gt;Dubai&lt;/strong&gt;"),
        "{escaped}"
    );

    let html = render(
        json!({}),
        Select::make("city")
            .options([SelectOption::new("dxb", label)])
            .searchable()
            .option_html(),
    );
    assert!(html.contains("<strong>Dubai</strong>!"), "{html}");
    // 搜索匹配用的转义纯文本副本仍带原文，这里只看真实标签。
    for removed in ["<b>", "<b ", "<script"] {
        assert!(!html.contains(removed), "{removed}: {html}");
    }

    // 非搜索 Select 同样渲染成自定义按钮面板，声明 option_html 后经白名单清洗输出 HTML。
    let plain = render(
        json!({}),
        Select::make("city")
            .options([SelectOption::new("dxb", label)])
            .option_html(),
    );
    assert!(!plain.contains("<select"), "{plain}");
    assert!(plain.contains("<strong>Dubai</strong>!"), "{plain}");
    for removed in ["<b>", "<b ", "<script"] {
        assert!(!plain.contains(removed), "{removed}: {plain}");
    }
}

#[test]
fn turning_off_label_wrapping_marks_the_option_text() {
    let html = render(
        json!({}),
        Select::make("city")
            .options([SelectOption::new("dxb", "Dubai")])
            .searchable()
            .without_option_label_wrap(),
    );

    assert!(html.contains("kxed-option-nowrap"), "{html}");
}
