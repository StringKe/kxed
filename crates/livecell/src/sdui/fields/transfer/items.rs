//! 一栏里的条目列表。双向模式每项带勾选框，单向模式的目标栏每项带移除按钮。

use super::render::Side;
use super::source::Resolved;
use crate::sdui::fields::choice::OptionText;
use crate::sdui::schema::ElementKind;
use crate::sdui::{view, RenderSink};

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
    let labelledby = format!("{name}-{}-title", side.token());
    sink.render(view! {
        <ul class={LIST.default_classes()} aria-labelledby={&labelledby}>
            @for item in items key=item.key.as_str() {
                @let text = OptionText::plain(&item.label).describe(item.description.as_deref());
                @let row_key = format!("transfer:{name}:{}:{}", side.token(), item.key);
                @let removal_btn = removal.filter(|_| !item.disabled).map(|(target, values)| {
                    let rest: Vec<&String> =
                        values.iter().filter(|value| *value != &item.key).collect();
                    let params = serde_json::to_string(&(target, rest))
                        .expect("transfer remove params serialize");
                    let label = remove_label(&item.label);
                    (params, label)
                });
                <li data-livecell-key={&row_key}>
                    @if checkable {
                        <label>
                            <input
                                type="checkbox"
                                class={ElementKind::CHECKBOX.default_classes()}
                                value={&item.key}
                                data-kxed-transfer-item=""
                                disabled={item.disabled}
                            >
                            {text.view()}
                        </label>
                    } else {
                        <span>
                            {text.view()}
                        </span>
                    }
                    {removal_btn.as_ref().map(|(params, label)| view! {
                        <button
                            type="button"
                            class={REMOVE.default_classes()}
                            aria-label={label}
                            data-livecell-click={crate::sdui::FIELD_SELECT}
                            data-livecell-params={params}
                        >
                            {crate::sdui::close_icon()}
                        </button>
                    })}
                </li>
            }
        </ul>
    });
}
