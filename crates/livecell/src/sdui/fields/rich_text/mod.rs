//! 富文本字段。字段值是文档 JSON，编辑能力来自浏览器端的 `kxedRichtext` 组件；服务端渲染工具栏、值载体与编辑器配置，提交时按同一份工具与协议校验文档。

mod control;
mod dropdown;
mod image;
mod panel;
mod rule;
mod tool;
mod toolbar;

#[cfg(test)]
mod tests;

pub use crate::sdui::rich_text::RichTextTool;
pub use tool::RichTextToolGroup;

use super::file_upload::{IntoAccept, Limits, DEFAULT_IMAGE_MIME_TYPES};
use crate::sdui::rich_text::{blank_value, RichTextRules};
use crate::sdui::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    nested::register_upload_context,
    validation::is_empty_value,
    Closure, ClosureCtx, ElementKind, IntoClosure, PreparedField,
};
use crate::sdui::{view, Assets, AttrBag, AttrBagExt, Lazy, RenderSink};
use rule::Policy;
use serde_json::Value;

/// 富文本字段。取值是 Tiptap 文档 JSON，空白文档就是 `null`；浏览器送来的文档按 `toolbar` 放开的节点、标记与属性严格校验，表外的内容报字段错误。
/// 读取与展示经 `RichTextDoc`，详情页用 `TextEntry::rich_text`。
/// 取值是对象，`format_state_using` 与 `after_state_hydrated` 这两个文本钩子对它不生效；编辑区没有占位文字，`placeholder` 同样不生效。
pub struct RichText {
    pub(super) field: Field,
    value: Closure<Value>,
    policy: Policy,
    image_context: Vec<(Closure<String>, Closure<String>)>,
    target_label: Option<Closure<String>>,
    link_label: Closure<String>,
    unlink_label: Closure<String>,
    url_label: Closure<String>,
    url_placeholder: Closure<String>,
}

impl RichText {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        let mut field = Field::new(name, ElementKind::RICH_TEXT);
        field.assets = Assets::default().styles([
            crate::sdui::style!(file: "assets/richtext.css"),
            crate::sdui::style!(file: "assets/richtext-body.css"),
        ]);
        field.wrapper_data = Closure::value("kxedRichtext()".to_string());
        field.blank_value = Some(no_content);
        Self {
            field,
            value: Closure::value(Value::Null),
            policy: Policy {
                tools: RichTextTool::DEFAULT.to_vec(),
                protocols: lowercased(RichTextRules::DEFAULT_LINK_PROTOCOLS),
                targets: None,
                image_url: None,
                limits: Limits {
                    accept: Some(DEFAULT_IMAGE_MIME_TYPES.into_accept()),
                    ..Limits::default()
                },
            },
            image_context: Vec::new(),
            target_label: None,
            link_label: crate::sdui::i18n::msg("sdui-richtext-link"),
            unlink_label: crate::sdui::i18n::msg("sdui-richtext-unlink"),
            url_label: crate::sdui::i18n::msg("sdui-richtext-url"),
            url_placeholder: Closure::value("https://".to_string()),
        }
        .sync_rule()
    }

    /// store 没有取值时的初值：Tiptap 文档 JSON 或 `Value::Null`。
    pub fn value(mut self, value: impl IntoClosure<Value>) -> Self {
        self.value = value.into_closure();
        self
    }

    /// 工具集合，顺序即渲染顺序；允许的节点与标记由它推出，浏览器与服务端同一张表。传空切片时不渲染工具栏。
    pub fn toolbar(mut self, tools: &[RichTextTool]) -> Self {
        self.policy.tools = tools.to_vec();
        self.sync_rule()
    }

    /// 链接允许的协议，不带冒号、大小写不敏感，浏览器与服务端各校验一次。默认 `http`、`https`、`mailto`。
    pub fn link_protocols(mut self, protocols: &[&str]) -> Self {
        self.policy.protocols = lowercased(protocols);
        self.sync_rule()
    }

    /// 声明一类可选的链接目标：`label` 是这类目标的名称，`options` 是 (value, label)。
    /// 声明后链接面板可在网址与目标之间二选一，选中的条目写成 `{target: value}`；不在选项里的目标校验不通过。
    pub fn link_targets(
        mut self,
        label: impl IntoClosure<String>,
        options: impl IntoClosure<Vec<(String, String)>>,
    ) -> Self {
        self.target_label = Some(label.into_closure());
        self.policy.targets = Some(options.into_closure());
        self.sync_rule()
    }

    closure_builders! {
        /// 链接面板的确认按钮文案。
        link_label(label: String);
        /// 链接面板的取消链接按钮文案。
        unlink_label(label: String);
        /// 链接面板里网址输入框的无障碍名称；声明了 `link_targets` 时也是下拉里代表「填网址」的那一项。
        url_label(label: String);
        /// 链接面板里网址输入框的 placeholder。
        url_placeholder(placeholder: String);
    }

    pub(crate) fn render_with_context(
        &self,
        parent_ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        let prepared = self.field.prepare(parent_ctx);
        let value = self.value_text(&prepared);
        let prepared = prepared.with_state(value.as_str());
        let ctx = prepared.ctx();
        let tools = self.policy.tools(&ctx);
        let images = tools.contains(&RichTextTool::Image);
        let locked = if self.field.is_disabled(&ctx) {
            Some("disabled")
        } else {
            self.field.readonly.get(&ctx).then_some("readonly")
        };
        if images && locked.is_none() && self.field.visible.get(&ctx) {
            let target = prepared.wire_target(&prepared.name);
            register_upload_context(&ctx, &target, &self.image_context);
        }
        prepared.wrap_control(
            FieldChrome::Group,
            |s| self.render_editor(&prepared, &ctx, &value, &tools, locked, s),
            sink,
        );
    }

    /// 载体的文本：空白文档与 `null` 都是空串。文档不合规时原样写出，由编辑器锁定并说明，不在这里丢内容。
    fn value_text(&self, prepared: &PreparedField<'_>) -> String {
        let text = |value: &Value| {
            if no_content(value) {
                String::new()
            } else {
                value.to_string()
            }
        };
        let ctx = prepared.ctx();
        match ctx.get(&prepared.name) {
            Some(value) => text(value),
            None => text(&self.value.get(&ctx)),
        }
    }

    fn render_editor(
        &self,
        prepared: &PreparedField<'_>,
        ctx: &ClosureCtx<'_>,
        value: &str,
        tools: &[RichTextTool],
        locked: Option<&str>,
        sink: &mut RenderSink<'_>,
    ) {
        crate::sdui::bundles::push_richtext(sink);
        let name = prepared.name.as_str();
        let control = &prepared.control_attributes();
        let mut attrs = AttrBag::new()
            .class(ElementKind::RICH_TEXT_EDITOR.default_classes())
            .attr("x-ref", "root")
            .data("livecell-key", format!("rich-text:{name}"))
            .data(
                "kxed-richtext",
                control::config(prepared, control, &self.policy, ctx),
            )
            .data("kxed-richtext-attrs", control::aria(prepared, control));
        if let Some(locked) = locked {
            attrs = attrs.data("kxed-richtext-locked", locked);
        }
        // 不进编辑器配置：配置一变浏览器就重建编辑器，而聚焦只在首次挂载时做一次。
        if self.field.autofocus.get(ctx) {
            attrs = attrs.boolean("data-kxed-richtext-autofocus", true);
        }
        let toolbar = &toolbar::Toolbar {
            name,
            tools,
            locked: locked.is_some(),
            ctx,
        };
        let images = tools.contains(&RichTextTool::Image);
        sink.render(view! {
            <div ..attrs>
                {Lazy::new(|s| {
                    control::render_value_input(prepared, control, value, s);
                    if !tools.is_empty() {
                        toolbar::render(toolbar, s);
                    }
                    if tools.contains(&RichTextTool::Link) {
                        panel::render_link(self, ctx, s);
                    }
                    if images {
                        panel::render_alt(ctx, s);
                    }
                    if tools.contains(&RichTextTool::Table) {
                        panel::render_table(ctx, s);
                    }
                    if images && locked.is_none() {
                        control::render_file_input(&self.policy, ctx, s);
                    }
                })}
                <div
                    class="kxed-rich-text-content"
                    id={name}
                    x-ref="mount"
                    data-livecell-ignore=""
                    data-livecell-key={format!("rich-text-content:{name}")}
                ></div>
                <div
                    class="kxed-rich-text-status"
                    x-ref="status"
                    data-livecell-ignore=""
                    data-livecell-key={format!("rich-text-status:{name}")}
                    tabindex="-1"
                ></div>
                @if locked.is_none() {
                    {Lazy::new(|s| panel::render_clear(ctx, s))}
                }
            </div>
        });
    }
}

/// 空串、空对象这类通用空值也归成 `null`：准入规则不检查空值，不在这里归一就会原样进库，读取时解析失败。
fn no_content(value: &Value) -> bool {
    is_empty_value(Some(value)) || blank_value(value)
}

/// 协议名不区分大小写，浏览器端按小写比较。
fn lowercased(protocols: &[&str]) -> Vec<String> {
    protocols
        .iter()
        .map(|protocol| protocol.to_ascii_lowercase())
        .collect()
}

field_builders!(RichText);
