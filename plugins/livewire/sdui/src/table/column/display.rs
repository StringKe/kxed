//! 展示型列：文本、图标、图片与颜色。四种列都只读记录，内容一律经 `Html::text` 转义，
//! 唯一的 trusted HTML 入口是 `TextColumn::html` 这个显式逃生口。

use super::builders::{column_builders, column_link_builders};
use super::chrome::Column;
use super::prepared::PreparedColumn;
use super::TableColumn;
use crate::schema::{Closure, ElementKind, IntoClosure};
use crate::value::{css_color, truncate};
use crate::{Html, HtmlImg, HtmlSpan, ToHtml};

/// 文本列。默认按 `cell_text` 规则文本化取值，`format_state_using` 覆盖这条规则。
pub struct TextColumn {
    column: Column,
    text: Option<Closure<String>>,
    html: Option<Closure<Html>>,
    prefix: Option<Closure<String>>,
    suffix: Option<Closure<String>>,
    limit: Option<usize>,
    badge: bool,
}

impl TextColumn {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            column: Column::new(name, ElementKind::TABLE_CELL),
            text: None,
            html: None,
            prefix: None,
            suffix: None,
            limit: None,
            badge: false,
        }
    }

    /// 自定义文本化。闭包上下文以整条记录为求值根，日期与金额这类本地化格式化
    /// 由产品在这里完成，schema 层不带任何区域设置。
    pub fn format_state_using(mut self, text: impl IntoClosure<String>) -> Self {
        self.text = Some(text.into_closure());
        self
    }

    /// 直接输出 `Html` 的逃生口。内容不做净化，产品必须自己保证它可信。
    pub fn html(mut self, html: impl IntoClosure<Html>) -> Self {
        self.html = Some(html.into_closure());
        self
    }

    pub fn prefix(mut self, prefix: impl IntoClosure<String>) -> Self {
        self.prefix = Some(prefix.into_closure());
        self
    }

    pub fn suffix(mut self, suffix: impl IntoClosure<String>) -> Self {
        self.suffix = Some(suffix.into_closure());
        self
    }

    /// 超过指定字符数后截断并补省略号。
    pub fn limit(mut self, characters: usize) -> Self {
        self.limit = Some(characters);
        self
    }

    /// 用 `kxed-tag` 药丸样式渲染文本。
    pub fn badge(mut self) -> Self {
        self.badge = true;
        self
    }
}

impl TableColumn for TextColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn cell(&self, cell: &PreparedColumn<'_>) -> Html {
        if let Some(html) = &self.html {
            return cell.linked(html.get(cell.ctx()));
        }
        let mut text = match &self.text {
            Some(text) => text.get(cell.ctx()),
            None => cell.text(),
        };
        if let Some(limit) = self.limit {
            text = truncate(&text, limit);
        }
        if let Some(prefix) = &self.prefix {
            text.insert_str(0, &prefix.get(cell.ctx()));
        }
        if let Some(suffix) = &self.suffix {
            text.push_str(&suffix.get(cell.ctx()));
        }
        let body = Html::text(&text);
        let body = if self.badge {
            HtmlSpan::new()
                .class(ElementKind::TAG.default_classes())
                .child(body)
                .to_html()
        } else {
            body
        };
        cell.linked(body)
    }
}

/// 图标列：把取值映射成一段图标 HTML。schema 层不自带图标集，图标由产品提供。
pub struct IconColumn {
    column: Column,
    icons: Vec<(String, Closure<Html>)>,
    fallback: Option<Closure<Html>>,
}

impl IconColumn {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            column: Column::new(name, ElementKind::TABLE_CELL),
            icons: Vec::new(),
            fallback: None,
        }
    }

    /// 取值文本化后等于 `value` 时用这个图标。
    pub fn icon(mut self, value: impl Into<String>, icon: impl IntoClosure<Html>) -> Self {
        self.icons.push((value.into(), icon.into_closure()));
        self
    }

    /// 布尔取值的两个图标，等价于登记 `true` 与 `false` 两条映射。
    pub fn boolean(self, truthy: impl IntoClosure<Html>, falsy: impl IntoClosure<Html>) -> Self {
        self.icon("true", truthy).icon("false", falsy)
    }

    /// 没有任何映射命中时的图标。不设置时退回文本，取值因此不会静默消失。
    pub fn fallback(mut self, icon: impl IntoClosure<Html>) -> Self {
        self.fallback = Some(icon.into_closure());
        self
    }
}

impl TableColumn for IconColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn cell(&self, cell: &PreparedColumn<'_>) -> Html {
        let state = cell.state();
        let icon = self
            .icons
            .iter()
            .find(|(value, _)| value == &state)
            .map(|(_, icon)| icon)
            .or(self.fallback.as_ref());
        let Some(icon) = icon else {
            return cell.linked(Html::text(&cell.text()));
        };
        let body = HtmlSpan::new()
            .role("img")
            .aria("label", cell.text())
            .child(icon.get(cell.ctx()))
            .to_html();
        cell.linked(body)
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

    pub fn size(mut self, width: u32, height: u32) -> Self {
        self.width = Some(width);
        self.height = Some(height);
        self
    }
}

impl TableColumn for ImageColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn cell(&self, cell: &PreparedColumn<'_>) -> Html {
        let source = match &self.src {
            Some(src) => src.get(cell.ctx()),
            None => cell.state(),
        };
        // src 与 href 是同一类外发地址，走同一道 scheme 白名单；被拒时只留 alt 文本。
        if source.is_empty() || !crate::url::safe_href(&source) {
            return cell.linked(Html::text(&cell.column().placeholder.get(cell.ctx())));
        }
        let alt = match &self.alt {
            Some(alt) => alt.get(cell.ctx()),
            None => cell.column().header_label(cell.ctx()),
        };
        let mut image = HtmlImg::new().src(source).alt(alt).loading("lazy");
        if let Some(width) = self.width {
            image = image.width(width);
        }
        if let Some(height) = self.height {
            image = image.height(height);
        }
        cell.linked(image.to_html())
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
    pub fn show_value(mut self) -> Self {
        self.show_value = true;
        self
    }
}

impl TableColumn for ColorColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn cell(&self, cell: &PreparedColumn<'_>) -> Html {
        let raw = match &self.color {
            Some(color) => color.get(cell.ctx()),
            None => cell.state(),
        };
        let Some(color) = css_color(&raw) else {
            return Html::text(&cell.text());
        };
        let mut swatch = HtmlSpan::new()
            .class(ElementKind::TAG.default_classes())
            .attr("style", format!("background:{color}"))
            .role("img")
            .aria("label", color);
        if self.show_value {
            swatch = swatch.child(Html::text(color));
        }
        swatch.to_html()
    }
}

column_builders!(TextColumn);
column_builders!(IconColumn);
column_builders!(ImageColumn);
column_builders!(ColorColumn);
column_link_builders!(TextColumn);
column_link_builders!(IconColumn);
column_link_builders!(ImageColumn);
