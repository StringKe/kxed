//! 图标、图片与颜色 entry：三者都只读记录，外发地址走 `is_safe_href`，颜色走 `css_color` 白名单，被拒的取值退回占位或纯文本，不会带着记录内容写进 inline style。

use super::builders::{entry_builders, entry_common_builders};
use super::chrome::{Entry, PreparedEntry};
use super::InfolistEntry;
use crate::sdui::schema::{Closure, ElementKind, IntoClosure};
use crate::sdui::value::css_color;
use crate::sdui::{PreEscaped, RenderSink};

const ICON_LABEL: ElementKind = ElementKind::new("kxed-infolist-icon-label");

/// 图标条目：把取值映射成一段图标 HTML 与一个颜色。schema 层不自带图标集，图标由产品提供。
pub struct IconEntry {
    entry: Entry,
    icons: Vec<(String, Closure<PreEscaped<String>>)>,
    colors: Vec<(String, Closure<String>)>,
    labels: Vec<(String, Closure<String>)>,
    fallback: Option<Closure<PreEscaped<String>>>,
}

impl IconEntry {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            entry: Entry::new(name, ElementKind::INFOLIST_ENTRY_VALUE),
            icons: Vec::new(),
            colors: Vec::new(),
            labels: Vec::new(),
            fallback: None,
        }
    }

    /// 取值文本化后等于 `value` 时图标旁写出的文字，同时是图标的可访问名。没有登记时可访问名是取值本身，图标又只靠形状表意，所以开关、锁这类状态图标要登记它。
    pub fn label_for(mut self, value: impl Into<String>, label: impl IntoClosure<String>) -> Self {
        self.labels.push((value.into(), label.into_closure()));
        self
    }

    /// 布尔取值的两段文字，等价于登记 `true` 与 `false` 两条。
    pub fn boolean_labels(
        self,
        truthy: impl IntoClosure<String>,
        falsy: impl IntoClosure<String>,
    ) -> Self {
        self.label_for("true", truthy).label_for("false", falsy)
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

    /// 布尔取值的两个图标，等价于登记 `true` 与 `false` 两条映射。
    pub fn boolean(
        self,
        truthy: impl IntoClosure<PreEscaped<String>>,
        falsy: impl IntoClosure<PreEscaped<String>>,
    ) -> Self {
        self.icon("true", truthy).icon("false", falsy)
    }

    /// 取值文本化后等于 `value` 时图标用这个颜色，只有过白名单的颜色才写进 inline style。
    pub fn color(mut self, value: impl Into<String>, color: impl IntoClosure<String>) -> Self {
        self.colors.push((value.into(), color.into_closure()));
        self
    }

    /// 没有任何映射命中时的图标。不设置时退回文本，取值因此不会静默消失。
    pub fn fallback(mut self, icon: impl IntoClosure<PreEscaped<String>>) -> Self {
        self.fallback = Some(icon.into_closure());
        self
    }
}

impl InfolistEntry for IconEntry {
    fn entry(&self) -> &Entry {
        &self.entry
    }

    fn value(&self, prepared: &PreparedEntry<'_>, sink: &mut RenderSink<'_>) {
        let state = prepared.state();
        if state.is_empty() {
            prepared.placeholder(sink);
            return;
        }
        let icon = matched(&self.icons, &state).or(self.fallback.as_ref());
        let Some(icon) = icon else {
            sink.buf.push_escaped(&state);
            return;
        };
        let label = matched(&self.labels, &state).map(|label| label.get(prepared.ctx()));
        sink.buf.push_static("<span class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::INFOLIST_ICON.default_classes());
        sink.buf.push_static("\"");
        if label.is_none() {
            sink.buf.push_static(" role=\"img\" aria-label=\"");
            sink.buf.push_attr_escaped(&state);
            sink.buf.push_static("\"");
        }
        if let Some(mapped) = matched(&self.colors, &state).map(|color| color.get(prepared.ctx())) {
            if let Some(color) = css_color(&mapped) {
                sink.buf.push_static(" style=\"color:");
                sink.buf.push_attr_escaped(color);
                sink.buf.push_static("\"");
            }
        }
        sink.buf.push_static(">");
        let icon = icon.get(prepared.ctx());
        match label {
            // 文字是可见内容，图标退成装饰，整段由文字读出。
            Some(label) => {
                sink.buf.push_static("<span aria-hidden=\"true\">");
                sink.buf.push_raw(icon.as_str());
                sink.buf.push_static("</span><span class=\"");
                sink.buf.push_attr_escaped(ICON_LABEL.default_classes());
                sink.buf.push_static("\">");
                sink.buf.push_escaped(&label);
                sink.buf.push_static("</span>");
            }
            None => {
                sink.buf.push_raw(icon.as_str());
            }
        }
        sink.buf.push_static("</span>");
    }
}

fn matched<'a, T>(mapping: &'a [(String, T)], state: &str) -> Option<&'a T> {
    mapping
        .iter()
        .find(|(value, _)| value == state)
        .map(|(_, mapped)| mapped)
}

/// 图片条目。取值默认就是图片地址，`src` 覆盖这条规则。
pub struct ImageEntry {
    entry: Entry,
    src: Option<Closure<String>>,
    alt: Option<Closure<String>>,
    size: Option<u32>,
    circular: bool,
}

impl ImageEntry {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            entry: Entry::new(name, ElementKind::INFOLIST_ENTRY_VALUE),
            src: None,
            alt: None,
            size: None,
            circular: false,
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

    /// 方形尺寸，单位是 CSS 像素。宽高同时写进属性，图片加载前不会跳版。
    pub fn square(mut self, pixels: u32) -> Self {
        self.size = Some(pixels);
        self
    }

    /// 圆形裁切。圆角是固定字面量而不是取值，因此直接写 inline style，不新增 utility class。
    pub fn circular(mut self) -> Self {
        self.circular = true;
        self
    }
}

impl InfolistEntry for ImageEntry {
    fn entry(&self) -> &Entry {
        &self.entry
    }

    fn value(&self, prepared: &PreparedEntry<'_>, sink: &mut RenderSink<'_>) {
        let source = match &self.src {
            Some(src) => src.get(prepared.ctx()),
            None => prepared.state(),
        };
        // src 与 href 是同一类外发地址，走同一道 scheme 白名单；被拒时只留占位。
        if source.is_empty() || !crate::sdui::url::is_safe_href(&source) {
            prepared.placeholder(sink);
            return;
        }
        let alt = match &self.alt {
            Some(alt) => alt.get(prepared.ctx()),
            None => prepared.entry().label_text(prepared.ctx()),
        };
        sink.buf.push_static("<img class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::INFOLIST_IMAGE.default_classes());
        if self.circular {
            sink.buf.push_static(" kxed-infolist-image-circle");
        }
        sink.buf.push_static("\" alt=\"");
        sink.buf.push_attr_escaped(&alt);
        sink.buf.push_static("\"");
        if let Some(size) = self.size {
            sink.buf.push_static(" height=\"");
            sink.buf.push_u64(u64::from(size));
            sink.buf.push_static("\"");
        }
        sink.buf.push_static(" loading=\"lazy\" src=\"");
        sink.buf.push_attr_escaped(&source);
        sink.buf.push_static("\"");
        if let Some(size) = self.size {
            sink.buf.push_static(" width=\"");
            sink.buf.push_u64(u64::from(size));
            sink.buf.push_static("\"");
        }
        sink.buf.push_static(">");
    }
}

/// 颜色条目：色块加颜色文本。只有能安全写进 inline style 的颜色才上色，其余取值退回纯文本。
pub struct ColorEntry {
    entry: Entry,
    color: Option<Closure<String>>,
}

impl ColorEntry {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            entry: Entry::new(name, ElementKind::INFOLIST_ENTRY_VALUE),
            color: None,
        }
    }

    pub fn color(mut self, color: impl IntoClosure<String>) -> Self {
        self.color = Some(color.into_closure());
        self
    }
}

impl InfolistEntry for ColorEntry {
    fn entry(&self) -> &Entry {
        &self.entry
    }

    fn value(&self, prepared: &PreparedEntry<'_>, sink: &mut RenderSink<'_>) {
        let raw = match &self.color {
            Some(color) => color.get(prepared.ctx()),
            None => prepared.state(),
        };
        let Some(color) = css_color(&raw) else {
            prepared.text_or_placeholder(&raw, sink);
            return;
        };
        sink.buf.push_static("<span class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::INFOLIST_COLOR.default_classes());
        sink.buf.push_static("\" role=\"img\" aria-label=\"");
        sink.buf.push_attr_escaped(color);
        sink.buf.push_static("\" style=\"background:");
        sink.buf.push_attr_escaped(color);
        sink.buf.push_static("\"></span> ");
        sink.buf.push_escaped(color);
    }
}

// IconEntry 与 ColorEntry 的 icon/color 是取值映射 API，与通用装饰同名，因此只取通用子集。
entry_common_builders!(IconEntry);
entry_builders!(ImageEntry);
entry_common_builders!(ColorEntry);
