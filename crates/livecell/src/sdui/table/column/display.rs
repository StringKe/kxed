//! 展示型列：文本、图标、图片与颜色。四种列都只读记录，内容一律经转义输出，唯一的 trusted HTML 入口是 `TextColumn::html` 这个显式逃生口。

use super::badge::BADGE;
use super::builders::{column_builders, column_common_builders, column_link_builders};
use super::chrome::Column;
use super::prepared::PreparedColumn;
use super::TableColumn;
use crate::sdui::display::display_style;
use crate::sdui::schema::{Closure, ElementKind, IntoClosure};
use crate::sdui::value::css_color;
use crate::sdui::{push_style, AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink};

/// 文本列。默认按 `cell_text` 规则文本化取值，`format_state_using` 覆盖这条规则。
/// 截断、前后缀、图标与复制按钮是所有列共用的装饰，由 `column_builders!` 提供。
pub struct TextColumn {
    column: Column,
    text: Option<Closure<String>>,
    html: Option<Closure<PreEscaped<String>>>,
    badge: bool,
    raw_bool: bool,
}

impl TextColumn {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            column: Column::new(name, ElementKind::TABLE_CELL),
            text: None,
            html: None,
            badge: false,
            raw_bool: false,
        }
    }

    /// 自定义文本化。闭包上下文以整条记录为求值根，日期与金额这类本地化格式化由产品在这里完成，schema 层不带任何区域设置。
    pub fn format_state_using(mut self, text: impl IntoClosure<String>) -> Self {
        self.text = Some(text.into_closure());
        self
    }

    /// 直接输出受信任 HTML 片段的逃生口。内容不做净化，产品必须自己保证它可信。
    pub fn html(mut self, html: impl IntoClosure<PreEscaped<String>>) -> Self {
        self.html = Some(html.into_closure());
        self
    }

    /// 用 Badge 药丸渲染文本，颜色随列的 `color`。按取值上色的药丸用 `BadgeColumn`。
    pub fn badge(mut self) -> Self {
        self.badge = true;
        self
    }

    /// 布尔值按原始 `"true"` / `"false"` 文本输出，不自动转成语义徽章。
    pub fn raw_bool(mut self) -> Self {
        self.raw_bool = true;
        self
    }
}

impl TableColumn for TextColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn cell(&self, cell: &PreparedColumn<'_>, sink: &mut RenderSink<'_>) {
        if let Some(html) = &self.html {
            cell.decorated(html.get(cell.ctx()), sink);
            return;
        }
        if self.text.is_none() && !self.raw_bool {
            if let Some(flag) = cell.raw_bool() {
                cell.decorated(
                    Lazy(|sink: &mut RenderSink<'_>| {
                        super::boolean::render_bool_badge(flag, cell.ctx().locale(), sink);
                    }),
                    sink,
                );
                return;
            }
        }
        if self.text.is_none() && !self.badge {
            if let Some(serde_json::Value::String(text)) = cell.value() {
                if !text.is_empty() && self.column.is_plain_text() {
                    cell.decorated_str(text.as_str(), sink);
                    return;
                }
            }
        }
        let text = match &self.text {
            Some(text) => cell.decorated_text(&text.get(cell.ctx())),
            None => cell.display_text(),
        };
        // 空值不装进胶囊：整列满是灰色「-」胶囊比一列空白更吵，淡色的占位符就够了。
        if self.badge && cell.state().trim().is_empty() {
            let text_ref = text.as_str();
            cell.decorated(
                Lazy(|sink: &mut RenderSink<'_>| {
                    push_style(sink, display_style());
                    sink.render(crate::view! {
                        <span class="kxed-cell-empty">{text_ref}</span>
                    });
                }),
                sink,
            );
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

    fn cell(&self, cell: &PreparedColumn<'_>, sink: &mut RenderSink<'_>) {
        let state = cell.state();
        let icon = self
            .icons
            .iter()
            .find(|(value, _)| value == &state)
            .map(|(_, icon)| icon)
            .or(self.fallback.as_ref());
        let Some(icon) = icon else {
            cell.decorated(cell.display_text(), sink);
            return;
        };
        // 这个取值没有图标（例如布尔列的「否」）时格子留空，窄屏卡片据此整行省略，不留只有列名的空白。
        let glyph = icon.get(cell.ctx());
        if glyph.as_str().is_empty() {
            return;
        }
        // 图标常包在行链接里成为它唯一的名称，只读取值会让读屏软件念出孤零零的 true。
        let custom = self
            .labels
            .iter()
            .find(|(value, _)| value == &state)
            .map(|(_, label)| label.get(cell.ctx()));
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

/// 图片列。取值默认就是图片地址，`src` 覆盖这条规则。
pub struct ImageColumn {
    column: Column,
    src: Option<Closure<String>>,
    alt: Option<Closure<String>>,
    width: Option<u32>,
    height: Option<u32>,
}

impl ImageColumn {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            column: Column::new(name, ElementKind::TABLE_CELL),
            src: None,
            alt: None,
            width: None,
            height: None,
        }
    }

    pub fn src(mut self, src: impl IntoClosure<String>) -> Self {
        self.src = Some(src.into_closure());
        self
    }

    pub fn alt(mut self, alt: impl IntoClosure<String>) -> Self {
        self.alt = Some(alt.into_closure());
        self
    }

    pub fn dimensions(mut self, width: u32, height: u32) -> Self {
        self.width = Some(width);
        self.height = Some(height);
        self
    }
}

impl TableColumn for ImageColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn shows_thumbnail(&self) -> bool {
        true
    }

    fn cell(&self, cell: &PreparedColumn<'_>, sink: &mut RenderSink<'_>) {
        let source = match &self.src {
            Some(src) => src.get(cell.ctx()),
            None => cell.state(),
        };
        // src 与 href 是同一类外发地址，走同一道 scheme 白名单；被拒时只留 alt 文本。
        if source.is_empty() || !crate::sdui::url::is_safe_href(&source) {
            cell.decorated(cell.column().placeholder.get(cell.ctx()), sink);
            return;
        }
        let alt = match &self.alt {
            Some(alt) => alt.get(cell.ctx()),
            None => cell.column().header_label(cell.ctx()),
        };
        cell.decorated(
            Lazy(|sink: &mut RenderSink<'_>| {
                let mut attrs = AttrBag::new()
                    .attr("src", &source)
                    .attr("alt", &alt)
                    .attr("loading", "lazy");
                if let Some(width) = self.width {
                    attrs = attrs.attr("width", width.to_string());
                }
                if let Some(height) = self.height {
                    attrs = attrs.attr("height", height.to_string());
                }
                sink.render(crate::view! {
                    <img ..&attrs>
                });
            }),
            sink,
        );
    }
}

/// 颜色列：把取值渲染成色块。只有能安全写进 inline style 的颜色才上色。
pub struct ColorColumn {
    column: Column,
    color: Option<Closure<String>>,
    show_value: bool,
}

impl ColorColumn {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            column: Column::new(name, ElementKind::TABLE_CELL),
            color: None,
            show_value: false,
        }
    }

    pub fn color(mut self, color: impl IntoClosure<String>) -> Self {
        self.color = Some(color.into_closure());
        self
    }

    /// 在色块里同时显示颜色文本。
    pub fn with_value(mut self) -> Self {
        self.show_value = true;
        self
    }
}

impl TableColumn for ColorColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn cell(&self, cell: &PreparedColumn<'_>, sink: &mut RenderSink<'_>) {
        let raw = match &self.color {
            Some(color) => color.get(cell.ctx()),
            None => cell.state(),
        };
        let Some(color) = css_color(&raw) else {
            sink.buf.push_escaped(&cell.text());
            return;
        };
        let attrs = AttrBag::new()
            .class(ElementKind::TAG.default_classes())
            .class(ElementKind::TABLE_SWATCH.default_classes())
            .attr("style", format!("background:{color}"))
            .role("img")
            .aria("label", color);
        let show = self.show_value;
        sink.render(crate::view! {
            <span ..&attrs>
                @if show {
                    {color}
                }
            </span>
        });
    }
}

// IconColumn、ImageColumn 与 ColorColumn 的 icon/size/color 是取值映射 API，与通用装饰同名，因此只取通用子集。
column_builders!(TextColumn);
column_common_builders!(IconColumn);
column_common_builders!(ImageColumn);
column_common_builders!(ColorColumn);
column_link_builders!(TextColumn);
column_link_builders!(IconColumn);
column_link_builders!(ImageColumn);
