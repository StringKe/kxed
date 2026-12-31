//! 展示型列：文本、图标、图片与颜色。四种列都只读记录，内容一律经转义输出，受信任自定义渲染入口是 `TextColumn::html` 与直写 `RenderSink` 的 `TextColumn::html_with`。

mod media;

pub use media::{ColorColumn, ImageColumn};

use super::TableColumn;
use super::badge::BADGE;
use super::builders::{column_builders, column_common_builders, column_link_builders};
use super::chrome::Column;
use super::prepared::PreparedColumn;
use crate::sdui::display::{display_style, render_empty};
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink, push_style};
use std::sync::Arc;

type CellRenderFn = Arc<dyn Fn(&ClosureCtx<'_>, &mut RenderSink<'_>) + Send + Sync>;

/// 文本列。默认按 `cell_text` 规则文本化取值，`format_state_using` 覆盖这条规则。
/// 截断、前后缀、图标与复制按钮是所有列共用的装饰，由 `column_builders!` 提供。
pub struct TextColumn {
    column: Column,
    text: Option<Closure<String>>,
    html: Option<Closure<PreEscaped<String>>>,
    html_with: Option<CellRenderFn>,
    badge: bool,
    raw_bool: bool,
}

impl TextColumn {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            column: Column::new(name, ElementKind::TABLE_CELL),
            text: None,
            html: None,
            html_with: None,
            badge: false,
            raw_bool: false,
        }
    }

    /// 自定义文本化。闭包上下文以整条记录为求值根，日期与金额这类本地化格式化由产品在这里完成，schema 层不带任何区域设置。
    pub fn format_state_using(mut self, text: impl IntoClosure<String>) -> Self {
        self.text = Some(text.into_closure());
        self
    }

    /// 直接输出受信任 HTML 片段。内容不做净化，产品必须自己保证它可信。
    pub fn html(mut self, html: impl IntoClosure<PreEscaped<String>>) -> Self {
        self.html = Some(html.into_closure());
        self.html_with = None;
        self
    }

    /// 直接向单元格 `RenderSink` 渲染受信任内容或子组件（如 `Badge`、`Tag`、`Schema`），零中间字符串分配，且子组件自带的样式与脚本资产会自动上浮到外层 `RenderSink` 并去重。
    /// 内容不做净化，产品必须自己保证手写 HTML 片段可信。
    pub fn html_with(
        mut self,
        render: impl Fn(&ClosureCtx<'_>, &mut RenderSink<'_>) + Send + Sync + 'static,
    ) -> Self {
        self.html = None;
        self.html_with = Some(Arc::new(render));
        self
    }

    /// 用 Badge 药丸渲染文本，颜色随列的 `color`。按取值上色的药丸用 `BadgeColumn`。
    pub fn badge(mut self) -> Self {
        self.badge = true;
        self
    }

    /// 同 [`Self::truncate`]，但省略号放在开头、露出末尾，适合前缀相同的键。全文仍在页面里，读屏与复制拿到完整取值。
    pub fn truncate_start(mut self) -> Self {
        self = self.truncate();
        self.column.truncate_start = true;
        self
    }

    /// 单元格用等宽字体（`--kxed-font-mono`），适合 ID、哈希与代码。
    pub fn monospace(mut self) -> Self {
        self.column.monospace = true;
        self
    }

    /// 布尔值按原始 `"true"` / `"false"` 文本输出，不自动转成语义徽章。
    pub fn raw_bool(mut self) -> Self {
        self.raw_bool = true;
        self
    }

    /// 零闭包声明式主副列合并：在主值下方展示同条记录中 `field` 字段的取值（支持点分路径），空值自动省略。
    pub fn subtitle_field(mut self, field: impl Into<String>) -> Self {
        let field = field.into();
        self.column.description_below = Some(Closure::new(move |ctx| {
            crate::sdui::value::cell_text(ctx.get(&field))
        }));
        self
    }
}

impl TableColumn for TextColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn cell(&self, cell: &PreparedColumn<'_>, sink: &mut RenderSink<'_>) {
        if let Some(render) = &self.html_with {
            if cell.has_title_link() {
                let html = sink.capture(|s| render(cell.ctx(), s));
                if !cell.render_empty_link(&html, sink) {
                    cell.decorated(PreEscaped(html), sink);
                }
                return;
            }
            cell.decorated(
                Lazy(|sink: &mut RenderSink<'_>| render(cell.ctx(), sink)),
                sink,
            );
            return;
        }
        if let Some(html) = &self.html {
            let html = html.get(cell.ctx());
            if !cell.render_empty_link(html.as_str(), sink) {
                cell.decorated(html, sink);
            }
            return;
        }
        if self.text.is_none()
            && !self.raw_bool
            && let Some(flag) = cell.raw_bool()
        {
            cell.decorated(
                Lazy(|sink: &mut RenderSink<'_>| {
                    super::boolean::render_bool_badge(flag, cell.ctx().locale(), sink);
                }),
                sink,
            );
            return;
        }
        if self.text.is_none()
            && !self.badge
            && let Some(serde_json::Value::String(text)) = cell.value()
            && !text.is_empty()
            && self.column.is_plain_text()
        {
            if !cell.render_empty_link(text, sink) {
                cell.decorated_str(text.as_str(), sink);
            }
            return;
        }
        let raw = match &self.text {
            Some(text) => text.get(cell.ctx()),
            None => cell.state(),
        };
        if cell.render_empty_link(&raw, sink) {
            return;
        }
        let text = cell.decorated_text(&raw);
        // 空值只出淡色占位符：不装进胶囊（整列灰胶囊比空白更吵），也不包列自己的链接与复制键。
        if self.text.is_none() && cell.state().trim().is_empty() {
            render_empty(text.as_str(), sink);
        } else if self.badge {
            let text_ref = text.as_str();
            cell.decorated(
                Lazy(|sink: &mut RenderSink<'_>| {
                    push_style(sink, display_style());
                    let attrs = AttrBag::new().class(BADGE).data("variant", "light");
                    sink.render(crate::view! {
                        <span ..&attrs>{text_ref}</span>
                    });
                }),
                sink,
            );
        } else {
            cell.decorated(text, sink);
        }
    }
}

/// 图标列：把取值映射成一段图标 HTML。schema 层不自带图标集，图标由产品提供。
pub struct IconColumn {
    column: Column,
    icons: Vec<(String, Closure<PreEscaped<String>>)>,
    labels: Vec<(String, Closure<String>)>,
    fallback: Option<Closure<PreEscaped<String>>>,
}

impl IconColumn {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            column: Column::new(name, ElementKind::TABLE_CELL),
            icons: Vec::new(),
            labels: Vec::new(),
            fallback: None,
        }
    }

    /// 取值文本化后等于 `value` 时用这个图标。
    pub fn icon(
        mut self,
        value: impl Into<String>,
        icon: impl IntoClosure<PreEscaped<String>>,
    ) -> Self {
        self.icons.push((value.into(), icon.into_closure()));
        self
    }

    /// 取值等于 `value` 时图标读给读屏软件的文字，不写时读取值本身。同一取值重复登记时后者覆盖前者，`boolean` 自带的「是」「否」因此能被产品换成具体原因。
    pub fn icon_label(mut self, value: impl Into<String>, label: impl IntoClosure<String>) -> Self {
        let value = value.into();
        self.labels.retain(|(known, _)| known != &value);
        self.labels.push((value, label.into_closure()));
        self
    }

    /// 布尔取值的两个图标，等价于登记 `true` 与 `false` 两条映射，图标读作「是」与「否」。
    pub fn boolean(
        self,
        truthy: impl IntoClosure<PreEscaped<String>>,
        falsy: impl IntoClosure<PreEscaped<String>>,
    ) -> Self {
        self.icon("true", truthy)
            .icon("false", falsy)
            .icon_label("true", crate::sdui::i18n::msg("sdui-yes"))
            .icon_label("false", crate::sdui::i18n::msg("sdui-no"))
    }

    /// 没有任何映射命中时的图标。不设置时退回文本，取值因此不会静默消失。
    pub fn fallback(mut self, icon: impl IntoClosure<PreEscaped<String>>) -> Self {
        self.fallback = Some(icon.into_closure());
        self
    }
}

impl TableColumn for IconColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn state_labels(&self, ctx: &ClosureCtx<'_>) -> Vec<(String, String)> {
        self.labels
            .iter()
            .map(|(value, label)| (value.clone(), label.get(ctx)))
            .collect()
    }

    fn cell(&self, cell: &PreparedColumn<'_>, sink: &mut RenderSink<'_>) {
        let state = cell.state();
        let icon = self
            .icons
            .iter()
            .find(|(value, _)| value == &state)
            .map(|(_, icon)| icon)
            .or(self.fallback.as_ref());
        let Some(icon) = icon else {
            if cell.render_empty_link(&state, sink) {
                return;
            }
            cell.decorated(cell.display_text(), sink);
            return;
        };
        let glyph = icon.get(cell.ctx());
        // 图标常包在行链接里成为它唯一的名称，只读取值会让读屏软件念出孤零零的 true。
        let custom = self
            .labels
            .iter()
            .find(|(value, _)| value == &state)
            .map(|(_, label)| label.get(cell.ctx()));
        // 这个取值没有图标（例如布尔列的「否」）时格子留空，窄屏卡片据此整行省略，不留只有列名的空白；带链接的标题列改出文字，否则这一行点不进去。
        if glyph.as_str().is_empty() {
            if cell.has_title_link() {
                let text = custom.unwrap_or(state);
                if !cell.render_empty_link(&text, sink) {
                    cell.decorated(text, sink);
                }
            }
            return;
        }
        let value = custom.clone().unwrap_or_else(|| cell.text());
        let label = format!("{}: {value}", self.column.header_label(cell.ctx()));
        let glyph_ref = &glyph;
        cell.decorated(
            Lazy(|sink: &mut RenderSink<'_>| {
                let mut attrs = AttrBag::new().role("img").aria("label", &label);
                if let Some(text) = &custom {
                    attrs = attrs.attr("title", text);
                }
                sink.render(crate::view! {
                    <span ..&attrs>{glyph_ref}</span>
                });
            }),
            sink,
        );
    }
}

// IconColumn、ImageColumn 与 ColorColumn 的 icon/size/color 是取值映射 API，与通用装饰同名，因此只取通用子集。
column_builders!(TextColumn);
column_common_builders!(IconColumn);
column_link_builders!(TextColumn);
column_link_builders!(IconColumn);
