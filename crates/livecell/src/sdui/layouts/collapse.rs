//! Collapse / Accordion：一组可折叠面板。每个面板是原生 `<details>`，开合写进 field store 的 `$collapse.<组>.<面板>`，服务端据此渲染 `open`，morph 与重挂之后开合不丢。
//! 手风琴模式由三层保证互斥：浏览器的 `<details name>`、切换脚本收起同组其他面板、服务端只认第一个展开项。

use super::span::{layouts_style, span_declarations, style_attribute, token};
use crate::sdui::schema::{
    field_api::component_asset_builders, Closure, ClosureCtx, ColumnSpan, IntoClosure, IntoSchema,
    Schema, SchemaSource, Size, Surface,
};
use crate::sdui::{
    push_assets, push_style, write_el, Assets, AttrBag, AttrBagExt, ComponentEvent,
    ComponentOperation, PreEscaped, RenderSink,
};
use serde_json::Value;

/// 面板开合在 field store 里的顶层命名空间。它是 UI 状态，不进任何表单的提交面。
pub const COLLAPSE_FIELD_ROOT: &str = "$collapse";

pub struct CollapsePanel {
    key: String,
    header: Closure<String>,
    schema: SchemaSource,
    content: Option<Closure<PreEscaped<String>>>,
    extra: Option<Closure<PreEscaped<String>>>,
    disabled: Closure<bool>,
    visible: Closure<bool>,
}

impl CollapsePanel {
    /// `key` 是面板在 store 与 DOM 里的身份，规整成只含字母、数字、`-` 与 `_` 的标识符。
    pub fn make(key: impl Into<String>, header: impl IntoClosure<String>) -> Self {
        Self {
            key: state_segment(&key.into(), "panel"),
            header: header.into_closure(),
            schema: Schema::new().into_schema(),
            content: None,
            extra: None,
            disabled: Closure::value(false),
            visible: Closure::value(true),
        }
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }

    pub fn content(mut self, content: impl IntoClosure<PreEscaped<String>>) -> Self {
        self.content = Some(content.into_closure());
        self
    }

    /// 标题栏右侧的操作区。它在 `<summary>` 之外渲染，里面的按钮不会触发开合。
    pub fn extra(mut self, extra: impl IntoClosure<PreEscaped<String>>) -> Self {
        self.extra = Some(extra.into_closure());
        self
    }

    /// 禁用的面板不能开合，store 里的取值也被忽略，只按声明的默认开合渲染。
    pub fn disabled(self) -> Self {
        self.disabled_if(true)
    }

    pub fn disabled_if(mut self, disabled: impl IntoClosure<bool>) -> Self {
        self.disabled = disabled.into_closure();
        self
    }

    pub fn visible(mut self, visible: impl IntoClosure<bool>) -> Self {
        self.visible = visible.into_closure();
        self
    }

    pub fn hidden(self) -> Self {
        self.hidden_if(true)
    }

    pub fn hidden_if(mut self, hidden: impl IntoClosure<bool>) -> Self {
        let hidden = hidden.into_closure();
        self.visible = Closure::new(move |ctx| !hidden.get(ctx));
        self
    }

    pub fn key(&self) -> &str {
        &self.key
    }
}

/// 一次开合变化，供 `live` 模式的 handler 把开合写进产品自己的偏好存储。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollapseChange {
    pub group: String,
    pub panel: String,
    pub open: bool,
}

pub struct Collapse {
    name: String,
    panels: Vec<CollapsePanel>,
    accordion: bool,
    surface: Closure<Surface>,
    live: bool,
    open: Closure<Vec<String>>,
    size: Closure<Size>,
    span: ColumnSpan,
    assets: Assets,
}

impl Collapse {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            name: state_segment(&name.into(), "collapse"),
            panels: Vec::new(),
            accordion: false,
            surface: Closure::value(Surface::default()),
            live: false,
            open: Closure::value(Vec::new()),
            size: Closure::value(Size::Md),
            span: ColumnSpan::default(),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);
    crate::sdui::layouts::layout_span_builders!(span);

    pub fn panel(mut self, panel: CollapsePanel) -> Self {
        self.panels.push(panel);
        self
    }

    pub fn panels(mut self, panels: impl IntoIterator<Item = CollapsePanel>) -> Self {
        self.panels.extend(panels);
        self
    }

    /// 手风琴：同一时刻最多展开一个面板。
    pub fn accordion(mut self) -> Self {
        self.accordion = true;
        self
    }

    /// 容器外观，缺省 `Surface::Auto`：最外层是带框卡片，嵌在其他容器里去掉外框，只留面板之间的分隔线。
    pub fn surface(mut self, surface: impl IntoClosure<Surface>) -> Self {
        self.surface = surface.into_closure();
        self
    }

    /// 每次开合立即发给服务端（`field:` 更新，组件 `event` 会收到），产品据此持久化偏好；缺省只用 `$set` 暂存，随下一次批次与重挂回到服务端，不单独产生请求。
    pub fn live(mut self) -> Self {
        self.live = true;
        self
    }

    /// store 里没有记录时默认展开哪些面板，通常来自产品保存的偏好。
    pub fn open(mut self, keys: impl IntoClosure<Vec<String>>) -> Self {
        self.open = keys.into_closure();
        self
    }

    /// 标题行与额外操作区的高度和字号档位；面板正文不受影响。
    pub fn size(mut self, size: impl IntoClosure<Size>) -> Self {
        self.size = size.into_closure();
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// 某个面板开合在 store 里的路径，形如 `$collapse.faq.billing`。
    pub fn state_path(&self, panel: &str) -> String {
        format!(
            "{COLLAPSE_FIELD_ROOT}.{}.{}",
            self.name,
            state_segment(panel, "panel")
        )
    }

    /// 本次渲染展开的面板。手风琴模式下只保留第一个；禁用面板忽略 store 里的取值。
    pub fn open_panels(&self, ctx: &ClosureCtx<'_>) -> Vec<String> {
        let defaults = self.open.get(ctx);
        let mut open = Vec::new();
        for panel in self.panels.iter().filter(|panel| panel.visible.get(ctx)) {
            let fallback = defaults
                .iter()
                .any(|key| state_segment(key, "panel") == panel.key);
            let stored = ctx
                .get(&self.state_path(&panel.key))
                .and_then(Value::as_bool);
            let is_open = if panel.disabled.get(ctx) {
                fallback
            } else {
                stored.unwrap_or(fallback)
            };
            if is_open && !(self.accordion && !open.is_empty()) {
                open.push(panel.key.clone());
            }
        }
        open
    }

    /// 把一条组件事件解回开合变化。目标不是本组面板或取值不是布尔时返回 `None`。
    pub fn change(&self, event: &ComponentEvent) -> Option<CollapseChange> {
        let ComponentOperation::Update { value } = &event.operation else {
            return None;
        };
        let prefix = format!("field:{COLLAPSE_FIELD_ROOT}.{}.", self.name);
        let panel = event.target.strip_prefix(&prefix)?;
        self.panels
            .iter()
            .find(|candidate| candidate.key == panel)?;
        Some(CollapseChange {
            group: self.name.clone(),
            panel: panel.to_string(),
            open: value.as_bool()?,
        })
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let open = self.open_panels(ctx);
        let mut attrs = AttrBag::new()
            .class("kxed-collapse")
            .data(Surface::DATA, self.surface.get(ctx).name())
            .data("livecell-key", format!("collapse:{}", self.name));
        if self.accordion {
            attrs = attrs.class("kxed-collapse-accordion");
        }
        if let Some(style) = style_attribute(span_declarations(&self.span, ctx)) {
            attrs = attrs.attr("style", style);
        }
        write_el(sink, "div", &attrs, |s| {
            for panel in self.panels.iter().filter(|panel| panel.visible.get(ctx)) {
                self.render_panel(panel, open.contains(&panel.key), ctx, s);
            }
        });
        push_style(sink, layouts_style());
        push_style(sink, crate::sdui::style!(file: "assets/collapse.css"));
        push_assets(sink, &self.assets);
    }

    fn render_panel(
        &self,
        panel: &CollapsePanel,
        open: bool,
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        let disabled = panel.disabled.get(ctx);
        let size = self.size.get(ctx).data_value();
        let mut item_attrs = AttrBag::new().class("kxed-collapse-item");
        if panel.extra.is_some() {
            item_attrs = item_attrs.class("kxed-collapse-has-extra");
        }
        write_el(sink, "div", &item_attrs, |s| {
            let mut details_attrs = AttrBag::new().class("kxed-collapse-panel").data(
                "livecell-key",
                format!("collapse:{}:{}", self.name, panel.key),
            );
            if self.accordion {
                details_attrs = details_attrs.attr("name", format!("kxed-collapse-{}", self.name));
            }
            if open {
                details_attrs = details_attrs.boolean("open", true);
            }
            if disabled {
                details_attrs = details_attrs.class("kxed-collapse-disabled");
            } else {
                details_attrs = details_attrs
                    .attr("x-data", "{}")
                    .attr("x-on:toggle", self.toggle_script(&panel.key));
            }
            write_el(s, "details", &details_attrs, |s2| {
                let mut summary_attrs = AttrBag::new().class("kxed-collapse-header");
                if let Some(size) = size {
                    summary_attrs = summary_attrs.data(Size::DATA, size);
                }
                if disabled {
                    // summary 的激活行为无法用 disabled 关掉：拦下 click（键盘的 Enter 与 Space 也经由 click），同时移出 Tab 顺序并声明 aria-disabled。
                    summary_attrs = summary_attrs
                        .aria("disabled", "true")
                        .tabindex(-1)
                        .attr("x-data", "{}")
                        .attr("x-on:click", "$event.preventDefault()");
                }
                let header = panel.header.get(ctx);
                write_el(s2, "summary", &summary_attrs, |s3| {
                    let icon_attrs = AttrBag::new()
                        .class("kxed-collapse-icon")
                        .aria("hidden", "true");
                    write_el(s3, "span", &icon_attrs, |_| {});
                    let title_attrs = AttrBag::new().class("kxed-collapse-title");
                    write_el(s3, "span", &title_attrs, |s4| s4.buf.push_escaped(&header));
                });
                let body_attrs = AttrBag::new().class("kxed-collapse-body");
                write_el(s2, "div", &body_attrs, |s3| {
                    panel.schema.get(ctx).render(ctx, s3);
                    if let Some(content) = &panel.content {
                        let html = content.get(ctx);
                        s3.buf.push_raw(&html.0);
                    }
                });
            });
            if let Some(extra) = &panel.extra {
                let mut area_attrs = AttrBag::new().class("kxed-collapse-extra");
                if let Some(size) = size {
                    area_attrs = area_attrs.data(Size::DATA, size);
                }
                let html = extra.get(ctx);
                write_el(s, "div", &area_attrs, |s2| s2.buf.push_raw(&html.0));
            }
        });
    }

    /// 路径只含规整后的标识符，嵌进 Alpine 字符串字面量不需要再转义。手风琴的互斥由同名 `<details name>` 交给浏览器，被收起的面板各自触发 toggle 写回自己的状态。
    fn toggle_script(&self, panel: &str) -> String {
        let path = self.state_path(panel);
        if self.live {
            format!("$kxed.request.update('field:{path}', $el.open)")
        } else {
            format!("$set('{path}', $el.open)")
        }
    }
}

/// store 路径段：纯数字会被 store 当成数组下标，把 `$collapse` 建成数组，因此补 `_` 前缀。
fn state_segment(raw: &str, fallback: &'static str) -> String {
    let segment = token(raw, fallback);
    if segment.bytes().all(|byte| byte.is_ascii_digit()) {
        format!("_{segment}")
    } else {
        segment
    }
}
