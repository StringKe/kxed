//! 富文本字段。字段值是 HTML 字符串，编辑器是浏览器端 `kxedRichtext` 组件里的 Jodit；服务端渲染值载体、编辑器配置与挂载位置。

mod config;
mod tool;

#[cfg(test)]
mod tests;

pub use tool::RichTextTool;

use super::file_upload::{DEFAULT_IMAGE_MIME_TYPES, IntoAccept};
use super::pin_input::carrier::without_attrs;
use crate::sdui::rich_text::RichTextPreset;
use crate::sdui::schema::{
    Closure, ClosureCtx, ElementKind, IntoClosure, PreparedField,
    field::{Field, FieldChrome},
    field_api::field_builders,
    nested::{register_import_upload, register_long_value, register_upload_context},
    shape::Leaf,
    validation::Rule,
};
use crate::sdui::{Assets, AttrBag, AttrBagExt, RenderSink, view};
use serde_json::{Map, Value};

/// 长度规则的 key，`validation_messages` 可按它覆盖文案。
const RULE_KEY: &str = "rich_text";

/// 富文本字段。取值是 HTML 字符串，没有内容就是空串；框架不检查也不改写它，上传的图片在里面写成 `media:<token>`。
/// 详情页用 `TextEntry::rich_text` 展示。编辑区没有占位文字，`placeholder` 不生效。
pub struct RichText {
    pub(super) field: Field,
    value: Closure<String>,
    preset: Option<RichTextPreset>,
    options: Value,
    tools: Option<Vec<RichTextTool>>,
    max_bytes: usize,
    content_css: Closure<String>,
    link_targets: Option<LinkTargets>,
    link_target_attribute: String,
    image_url: Option<Closure<String>>,
    accept: Closure<Vec<String>>,
    image_max_size: Option<Closure<usize>>,
    image_context: Vec<(Closure<String>, Closure<String>)>,
    import_images: Closure<bool>,
}

type LinkTargets = (Closure<String>, Closure<Vec<(String, String)>>);

impl RichText {
    /// `max_bytes` 的默认值。
    pub const DEFAULT_MAX_BYTES: usize = 512 * 1024;
    /// `max_bytes` 能设到的最大值。
    pub const MAX_BYTES: usize = 1024 * 1024;

    pub fn make(name: impl IntoClosure<String>) -> Self {
        let mut field = Field::new(name, ElementKind::RICH_TEXT);
        field.assets = Assets::default().styles([
            crate::sdui::style!(file: "assets/richtext.css"),
            crate::sdui::style!(file: "assets/richtext-theme.css"),
            crate::sdui::style!(file: "assets/richtext-body.css"),
        ]);
        field.wrapper_data = Closure::value("kxedRichtext()".to_string());
        Self {
            field,
            value: Closure::value(String::new()),
            preset: None,
            options: Value::Null,
            tools: None,
            max_bytes: 0,
            content_css: Closure::value(String::new()),
            link_targets: None,
            link_target_attribute: "data-link-target".to_string(),
            image_url: None,
            accept: DEFAULT_IMAGE_MIME_TYPES.into_accept(),
            image_max_size: None,
            image_context: Vec::new(),
            import_images: Closure::value(false),
        }
        .max_bytes(Self::DEFAULT_MAX_BYTES)
    }

    closure_builders! {
        /// store 没有取值时的初值，HTML 字符串。
        value(html: String);
        /// 正文样式文本，只作用在编辑区里。详情页把同一份传给 `TextEntry::rich_text`，两边看到的正文就一致。
        content_css(css: String);
    }

    /// 本字段的配置预设，不设时用应用级的。
    pub fn preset(mut self, preset: RichTextPreset) -> Self {
        self.preset = Some(preset);
        self
    }

    /// Jodit 原生选项，JSON 对象，叠加在预设与应用级选项之上：对象递归合并，数组与标量整个替换。
    /// 函数类选项写不进 JSON，由应用脚本在 `window.kxedRichTextSetup(options, field)` 里设置。
    pub fn options(mut self, options: Value) -> Self {
        self.options = options;
        self
    }

    /// 工具栏只放这些常用工具，顺序即显示顺序；空切片不要工具栏。不调用时用 Jodit 原生工具栏。
    pub fn toolbar(mut self, tools: &[RichTextTool]) -> Self {
        self.tools = Some(tools.to_vec());
        self
    }

    /// 正文的长度上限，按 UTF-8 字节，超过 `MAX_BYTES` 时按 `MAX_BYTES`。只放宽这一个字段，消息装不下的正文分片送达。
    pub fn max_bytes(mut self, bytes: usize) -> Self {
        let limit = bytes.min(Self::MAX_BYTES);
        self.max_bytes = limit;
        self.field.rules.retain(|rule| rule.key() != RULE_KEY);
        self.field
            .rules
            .push(Rule::custom_with_key(RULE_KEY, move |value, ctx| {
                let length = value.and_then(Value::as_str).map_or(0, str::len);
                // 用户改不了的取值不拦，否则整张表单都保存不了。
                if length > limit && !ctx.is_locked() {
                    return Err(ctx.sdui("sdui-rule-richtext-too-long"));
                }
                Ok(())
            }));
        self
    }

    /// 声明一类可选的链接目标：`label` 是这类目标的名称，`options` 是 (value, label)。选中的 value 写进 `link_target_attribute` 指定的属性。
    pub fn link_targets(
        mut self,
        label: impl IntoClosure<String>,
        options: impl IntoClosure<Vec<(String, String)>>,
    ) -> Self {
        self.link_targets = Some((label.into_closure(), options.into_closure()));
        self
    }

    /// 链接目标写到 `<a>` 的哪个属性，默认 `data-link-target`。
    pub fn link_target_attribute(mut self, name: impl Into<String>) -> Self {
        self.link_target_attribute = name.into();
        self
    }

    /// 图片显示地址模板，必须恰好含一个 `{token}`，且是相对地址或 `http`、`https` 地址；不合规时按没声明处理。
    /// 声明它才能插入本站图片。模板变化时浏览器会重建编辑器并清空撤销记录，不要写入随渲染变化的内容。
    pub fn image_url(mut self, template: impl IntoClosure<String>) -> Self {
        self.image_url = Some(template.into_closure());
        self
    }

    /// 允许上传的图片类型，写法同 `FileUpload::accept`，默认 `DEFAULT_IMAGE_MIME_TYPES`。浏览器端据此过滤，应用在上传处理函数里判定实际内容。
    pub fn image_accept(mut self, accept: impl IntoAccept) -> Self {
        self.accept = accept.into_accept();
        self
    }

    /// 单张图片的体积上限，单位字节。浏览器端据此过滤，服务端的上限由运行时配置与上传处理函数决定。
    pub fn image_max_size_bytes(mut self, bytes: impl IntoClosure<usize>) -> Self {
        self.image_max_size = Some(bytes.into_closure());
        self
    }

    /// 附带服务端可信上传上下文键值，语义同 `FileUpload::upload_context`。
    pub fn image_upload_context(
        mut self,
        key: impl IntoClosure<String>,
        value: impl IntoClosure<String>,
    ) -> Self {
        self.image_context
            .push((key.into_closure(), value.into_closure()));
        self
    }

    /// 把正文里的外部图片转存成本站图片，默认不转存。地址交给 `UploadHandler::on_import` 登记的函数，没有登记时转存失败。
    pub fn import_images(self) -> Self {
        self.import_images_if(true)
    }

    /// 按条件决定是否转存外部图片。
    pub fn import_images_if(mut self, import: impl IntoClosure<bool>) -> Self {
        self.import_images = import.into_closure();
        self
    }

    /// 可用的图片地址模板；没有声明或不合规时为 `None`。
    fn image_template(&self, ctx: &ClosureCtx<'_>) -> Option<String> {
        let template = self.image_url.as_ref()?.get(ctx);
        let usable = template.matches("{token}").count() == 1
            && crate::sdui::url::is_safe_href(&template.replace("{token}", "x"));
        usable.then_some(template)
    }

    pub(crate) fn render_with_context(
        &self,
        parent_ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        let (prepared, value) = self.field.bind(&self.value, parent_ctx);
        let prepared = prepared.shaped(Leaf::Rich);
        let ctx = prepared.ctx();
        let locked = if self.field.is_disabled(&ctx) {
            Some("disabled")
        } else {
            self.field.readonly.get(&ctx).then_some("readonly")
        };
        if locked.is_none() && self.field.visible.get(&ctx) {
            register_long_value(&ctx, &prepared.name, self.max_bytes);
            let target = prepared.wire_target(&prepared.name);
            if self.import_images.get(&ctx) {
                register_import_upload(&ctx, &target);
            }
            if self.image_template(&ctx).is_some() {
                register_upload_context(&ctx, &target, &self.image_context);
            }
        }
        prepared.wrap_control(
            FieldChrome::Group,
            |s| self.render_editor(&prepared, &ctx, &value, locked, s),
            sink,
        );
    }

    fn render_editor(
        &self,
        prepared: &PreparedField<'_>,
        ctx: &ClosureCtx<'_>,
        value: &str,
        locked: Option<&'static str>,
        sink: &mut RenderSink<'_>,
    ) {
        crate::sdui::bundles::push_richtext(sink);
        let name = prepared.name.as_str();
        let control = prepared.control_attributes();
        let settings = crate::sdui::rich_text::current();
        let mut attrs = AttrBag::new()
            .class(ElementKind::RICH_TEXT_EDITOR.default_classes())
            .attr("x-ref", "root")
            // 语言页签把正文的书写方向写在面板上，编辑器界面跟随后台语言，不能继承它。
            .attr("dir", ctx.locale().direction().as_str())
            .data("livecell-key", format!("rich-text:{name}"))
            .data("kxed-richtext", self.config(prepared, ctx, &settings))
            .data("kxed-richtext-attrs", aria(prepared, &control));
        if let Some(locked) = locked {
            attrs = attrs.data("kxed-richtext-locked", locked);
        }
        // 不进编辑器配置：配置一变浏览器就重建编辑器，而聚焦只在首次挂载时做一次。
        if self.field.autofocus.get(ctx) {
            attrs = attrs.boolean("data-kxed-richtext-autofocus", true);
        }
        // runtime 读值与恢复表单态只认 input、select、textarea，wire 契约因此都在这个载体上。
        let carrier = AttrBag::new()
            .id(format!("{name}-value"))
            .merge(&without_attrs(
                &control,
                &["class", "placeholder", "autofocus"],
            ))
            .name(name)
            .attr("type", "hidden")
            .attr("value", value)
            .data("livecell-parts", self.max_bytes.to_string())
            .attr("x-ref", "value")
            .attr("x-on:input", "adopt()");
        sink.render(view! {
            <div ..attrs>
                <input ..carrier>
                <div
                    class="kxed-rich-text-content"
                    id={name}
                    x-ref="mount"
                    data-livecell-ignore=""
                    data-livecell-key={format!("rich-text-content:{name}")}
                ></div>
            </div>
        });
    }
}

/// 可编辑元素由脚本创建，它的可访问名称、说明与校验状态收成一个 JSON 对象转交。
fn aria(prepared: &PreparedField<'_>, control: &AttrBag) -> String {
    let labelled = prepared.labelled(control.clone());
    let aria: Map<String, Value> = labelled
        .entries()
        .iter()
        .filter(|(name, _)| name.starts_with("aria-"))
        .filter_map(|(name, value)| Some((name.to_string(), value.as_deref()?.into())))
        .collect();
    Value::Object(aria).to_string()
}

field_builders!(RichText);
