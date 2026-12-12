//! 一栏里的条目列表。双向模式每项带勾选框，单向模式的目标栏每项带移除按钮。

use super::render::Side;
use super::source::Resolved;
use crate::sdui::fields::choice::OptionText;
use crate::sdui::schema::ElementKind;
use crate::sdui::{write_el, write_void_el, AttrBag, AttrBagExt, RenderSink, RenderSsr};

const LIST: ElementKind = ElementKind::new("kxed-transfer-list");
const REMOVE: ElementKind = ElementKind::new("kxed-transfer-remove");

/// 移除按钮的参数里是移除这一项后的完整数组。
pub(super) fn render_list(
    name: &str,
    side: Side,
    items: &[Resolved],
    interactive: bool,
    removal: Option<(&str, &[String])>,
    remove_label: &dyn Fn(&str) -> String,
    sink: &mut RenderSink<'_>,
) {
    let checkable = interactive && removal.is_none();
    let list_attrs = AttrBag::new()
        .class(LIST.default_classes())
        .aria("labelledby", format!("{name}-{}-title", side.token()));
    write_el(sink, "ul", &list_attrs, |s| {
        for item in items {
            let text = OptionText::plain(&item.label).describe(item.description.as_deref());
            let row_attrs = AttrBag::new().data(
                "livecell-key",
                format!("transfer:{name}:{}:{}", side.token(), item.key),
            );
            write_el(s, "li", &row_attrs, |s| {
                if checkable {
                    let mut input = AttrBag::new()
                        .attr("type", "checkbox")
                        .class(ElementKind::CHECKBOX.default_classes())
                        .attr("value", &item.key)
                        .data("kxed-transfer-item", "");
                    if item.disabled {
                        input = input.boolean("disabled", true);
                    }
                    write_el(s, "label", &AttrBag::new(), |s| {
                        write_void_el(s.buf, "input", &input);
                        text.render(s);
                    });
                } else {
                    write_el(s, "span", &AttrBag::new(), |s| {
                        text.render(s);
                    });
                }
                if let Some((target, values)) = removal.filter(|_| !item.disabled) {
                    let rest: Vec<&String> =
                        values.iter().filter(|value| *value != &item.key).collect();
                    let params = serde_json::to_string(&(target, rest))
                        .expect("transfer remove params serialize");
                    let btn_attrs = AttrBag::new()
                        .attr("type", "button")
                        .class(REMOVE.default_classes())
                        .aria("label", remove_label(&item.label))
                        .data("livecell-click", crate::sdui::FIELD_SELECT)
                        .data("livecell-params", params);
                    write_el(s, "button", &btn_attrs, |s| {
                        crate::sdui::close_icon().render_to(s);
                    });
                }
            });
        }
    });
}
