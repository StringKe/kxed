//! 一栏里的条目列表。双向模式每项带勾选框，单向模式的目标栏每项带移除按钮。

use super::render::Side;
use super::source::Resolved;
use crate::sdui::fields::choice::OptionText;
use crate::sdui::schema::ElementKind;
use crate::sdui::{HtmlButton, HtmlInput, HtmlLabel, HtmlLi, HtmlSpan, HtmlUl, ToHtml};

const LIST: ElementKind = ElementKind::new("kxed-transfer-list");
const REMOVE: ElementKind = ElementKind::new("kxed-transfer-remove");

/// 移除按钮的参数里是移除这一项后的完整数组。
pub(super) fn list(
    name: &str,
    side: Side,
    items: &[Resolved],
    interactive: bool,
    removal: Option<(&str, &[String])>,
    remove_label: &dyn Fn(&str) -> String,
) -> HtmlUl {
    let checkable = interactive && removal.is_none();
    let rows = items.iter().map(|item| {
        let text = OptionText::plain(&item.label).describe(item.description.as_deref());
        let mut row = HtmlLi::new().data(
            "livecell-key",
            format!("transfer:{name}:{}:{}", side.token(), item.key),
        );
        if checkable {
            let mut input = HtmlInput::new()
                .r#type("checkbox")
                .class(ElementKind::CHECKBOX.default_classes())
                .value(&item.key)
                .data("kxed-transfer-item", "");
            if item.disabled {
                input = input.disabled();
            }
            row = row.child(HtmlLabel::new().child(input).child(text.render()));
        } else {
            row = row.child(HtmlSpan::new().child(text.render()));
        }
        if let Some((target, values)) = removal.filter(|_| !item.disabled) {
            let rest: Vec<&String> = values.iter().filter(|value| *value != &item.key).collect();
            let params =
                serde_json::to_string(&(target, rest)).expect("transfer remove params serialize");
            row = row.child(
                HtmlButton::new()
                    .r#type("button")
                    .class(REMOVE.default_classes())
                    .aria("label", remove_label(&item.label))
                    .data("livecell-click", crate::sdui::FIELD_SELECT)
                    .data("livecell-params", params)
                    .child(crate::sdui::close_icon()),
            );
        }
        row.to_html()
    });
    HtmlUl::new()
        .class(LIST.default_classes())
        .aria("labelledby", format!("{name}-{}-title", side.token()))
        .children(rows)
}
