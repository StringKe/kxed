//! 值载体与编辑区。wire 契约挂在 hidden input 上，可见控件属性挂在 `<trix-editor>` 上，两者靠 id 关联：Trix 从 `input` 属性指向的元素读初值，并在每次变更后写回它的 value。

use crate::sdui::schema::{ClosureCtx, PreparedField};
use crate::sdui::{Html, HtmlElement, HtmlInput, ToHtml};

/// hidden input 的 ref 名，与 runtime `kxedRichtext` 读的 `$refs.richTextValue` 一致。ref 注册在字段外壳那一层 `x-data` 上，每个字段各有一份外壳，同一页面上的多个富文本字段因此不会互相串。
pub(super) const VALUE_REF: &str = "richTextValue";

/// 字段外壳的 `x-data`。`trix-change` 到不了 model handler，组件的 `sync()` 让 hidden input 自己冒泡一个 `input` 事件，此刻 Trix 已经把最新 HTML 写进它的 value。
pub(super) const SCOPE: &str = "kxedRichtext()";

/// 一次渲染里三个元素的 id。Trix 用 `input` 与 `toolbar` 属性按 id 查找，编辑区自己用字段名做 id，点击 label 时浏览器按 `for` 找到这个可聚焦的控件。
pub(super) struct Ids {
    pub editor: String,
    pub value: String,
    pub toolbar: String,
}

impl Ids {
    pub(super) fn new(name: &str) -> Self {
        Self {
            editor: name.to_string(),
            value: format!("{name}-value"),
            toolbar: format!("{name}-toolbar"),
        }
    }
}

/// 承载字段值的 hidden input。值只进 `value` 属性，按属性规则转义，因此存进来的 HTML 不会在这里变成可执行标记。
pub(super) fn value_input(prepared: &PreparedField<'_>, ids: &Ids, value: &str) -> Html {
    HtmlInput::new()
        .with_attributes(
            prepared
                .control_attributes()
                .without("class")
                .without("placeholder")
                .without("autofocus"),
        )
        .id(&ids.value)
        .r#type("hidden")
        .name(&prepared.name)
        .value(value)
        .attr("x-ref", VALUE_REF)
        .to_html()
}

/// 编辑区。它不带任何子节点：内容由 Trix 从 hidden input 的 value 载入，服务端一侧永远不把这段 HTML 写成标记。
/// wire 属性留在 hidden input 上，因为 runtime 的读值与表单态恢复只认 input、select、textarea 三种元素。
pub(super) fn editor(prepared: &PreparedField<'_>, ctx: &ClosureCtx<'_>, ids: &Ids) -> Html {
    let field = prepared.field();
    let control = prepared
        .control_attributes()
        .without("data-livecell-model")
        .without("data-livecell-events")
        .without("data-livecell-debounce")
        .without("data-livecell-restore")
        .without("data-livecell-bind")
        .without("required")
        .without("disabled")
        .without("readonly");
    // `<trix-editor>` 不是 labelable 元素，`<label for>` 指过来也不会成为它的名称。
    let mut attributes = prepared.labelled(control);
    // Trix 只在元素还没有 contenteditable 属性时才自己设置它，显式写 false 才锁得住；aria 状态区分禁用与只读，读屏与外框样式据此取不同的外观。
    if field.is_disabled(ctx) {
        attributes = attributes
            .attr("contenteditable", "false")
            .aria("disabled", "true");
    } else if field.readonly.get(ctx) {
        attributes = attributes
            .attr("contenteditable", "false")
            .aria("readonly", "true");
    }
    HtmlElement::new("trix-editor")
        .with_attributes(attributes)
        .id(&ids.editor)
        .data("livecell-invalid-for", &prepared.name)
        .attr("input", &ids.value)
        .attr("toolbar", &ids.toolbar)
        .to_html()
}
