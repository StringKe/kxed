//! 品牌位：侧栏顶部的 logo 与产品名。带链接时整块是一个可点区域，没有链接时退回普通容器，避免渲染一个指向 `#` 的假链接。

use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure};
use crate::sdui::{
    escape_attr_into, push_style, AttrBag, AttrBagExt, PreEscaped, RenderSink, RenderSsr,
};

#[derive(Clone)]
pub struct Brand {
    name: Closure<String>,
    logo: Option<Closure<PreEscaped<String>>>,
    wordmark: Option<Closure<PreEscaped<String>>>,
    url: Option<Closure<String>>,
    hidden_name: Closure<bool>,
}

impl Brand {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            name: name.into_closure(),
            logo: None,
            wordmark: None,
            url: None,
            hidden_name: Closure::value(false),
        }
    }

    /// 自定义 logo 内容，inline SVG 与图片都可以。
    pub fn logo(mut self, logo: impl IntoClosure<PreEscaped<String>>) -> Self {
        self.logo = Some(logo.into_closure());
        self
    }

    /// 用一张图片作为 logo。alt 留空是有意的：产品名紧跟其后，重复朗读同一个名字对读屏用户只是噪音。
    pub fn logo_image(self, src: impl IntoClosure<String>, alt: impl IntoClosure<String>) -> Self {
        let alt = alt.into_closure();
        self.logo(images(src.into_closure(), None, Some(alt)))
    }

    /// 明暗两份 logo：当前配色（含手动切换的主题）只显示对应的一张。
    pub fn logo_image_themed(
        self,
        light: impl IntoClosure<String>,
        dark: impl IntoClosure<String>,
        alt: impl IntoClosure<String>,
    ) -> Self {
        let alt = alt.into_closure();
        self.logo(images(
            light.into_closure(),
            Some(dark.into_closure()),
            Some(alt),
        ))
    }

    /// 横版 logo（含产品名的字标）：侧栏展开时代替 logo 加产品名，桌面折叠后换回 logo（没配 logo 时是首字方块）。产品名降级成整块的可访问名。
    pub fn wordmark_image(mut self, src: impl IntoClosure<String>) -> Self {
        self.wordmark = Some(images(src.into_closure(), None, None));
        self
    }

    /// 明暗两份横版 logo，规则同 `wordmark_image` 与 `logo_image_themed`。
    pub fn wordmark_image_themed(
        mut self,
        light: impl IntoClosure<String>,
        dark: impl IntoClosure<String>,
    ) -> Self {
        self.wordmark = Some(images(
            light.into_closure(),
            Some(dark.into_closure()),
            None,
        ));
        self
    }

    pub fn url(mut self, url: impl IntoClosure<String>) -> Self {
        self.url = Some(url.into_closure());
        self
    }

    /// 只显示 logo，产品名降级成可访问名。
    pub fn hidden_name(self) -> Self {
        self.hidden_name_if(true)
    }

    pub fn hidden_name_if(mut self, hidden: impl IntoClosure<bool>) -> Self {
        self.hidden_name = hidden.into_closure();
        self
    }

    pub(crate) fn name_text(&self, ctx: &ClosureCtx<'_>) -> String {
        self.name.get(ctx)
    }

    pub fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let name = self.name.get(ctx);
        let hidden = self.hidden_name.get(ctx) || self.wordmark.is_some();
        let frame = Frame {
            name: &name,
            hidden,
            wordmark: self.wordmark.is_some(),
        };
        let url = self.url.as_ref().map(|u| u.get(ctx));
        let is_link = url
            .as_deref()
            .is_some_and(crate::sdui::url::is_safe_href);
        let mut attrs = AttrBag::new().class(ElementKind::BRAND.default_classes());
        if let Some(href) = url.as_deref().filter(|_| is_link) {
            attrs = attrs.attr("href", href).data("livecell-navigate", "");
        }
        if frame.hidden {
            attrs = attrs.aria("label", frame.name);
        }
        if frame.wordmark {
            attrs = attrs.data("kxed-wordmark", "");
        }
        if is_link {
            sink.buf.push_static("<a");
            attrs.write_to(sink.buf);
            sink.buf.push_static(">");
        } else {
            sink.buf.push_static("<div");
            attrs.write_to(sink.buf);
            sink.buf.push_static(">");
        }
        match &self.logo {
            Some(logo) => {
                sink.buf.push_static("<span class=\"");
                sink.buf
                    .push_attr_escaped(ElementKind::BRAND_LOGO.default_classes());
                sink.buf.push_static("\" aria-hidden=\"true\">");
                logo.get(ctx).render_to(sink);
                sink.buf.push_static("</span>");
            }
            None => render_initial(&name, sink),
        }
        if let Some(wordmark) = &self.wordmark {
            sink.buf.push_static("<span class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::BRAND_WORDMARK.default_classes());
            sink.buf.push_static("\" aria-hidden=\"true\">");
            wordmark.get(ctx).render_to(sink);
            sink.buf.push_static("</span>");
        }
        if !hidden {
            sink.buf.push_static("<span class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::BRAND_NAME.default_classes());
            sink.buf.push_static("\">");
            sink.buf.push_escaped(&name);
            sink.buf.push_static("</span>");
        }
        if is_link {
            sink.buf.push_static("</a>");
        } else {
            sink.buf.push_static("</div>");
        }
        push_style(sink, crate::sdui::style!(file: "assets/panel-brand.css"));
    }
}

struct Frame<'a> {
    name: &'a str,
    hidden: bool,
    wordmark: bool,
}

/// 一张或明暗两张图片；明暗由 panel-brand.css 按当前配色显示其中一张。地址与正文图片走同一道白名单，被拒的那张不渲染。
fn images(
    light: Closure<String>,
    dark: Option<Closure<String>>,
    alt: Option<Closure<String>>,
) -> Closure<PreEscaped<String>> {
    Closure::new(move |ctx: &ClosureCtx<'_>| {
        let alt = alt.as_ref().map(|alt| alt.get(ctx)).unwrap_or_default();
        let mut out = String::new();
        let mut push_img = |src: String, class: Option<&str>| {
            if !crate::sdui::url::is_safe_href(&src) {
                return;
            }
            out.push_str("<img");
            if let Some(class) = class {
                out.push_str(" class=\"");
                escape_attr_into(&mut out, class);
                out.push('"');
            }
            out.push_str(" src=\"");
            escape_attr_into(&mut out, &src);
            out.push_str("\" alt=\"");
            escape_attr_into(&mut out, &alt);
            out.push_str("\" decoding=\"async\">");
        };
        match &dark {
            Some(dark) => {
                push_img(light.get(ctx), Some("kxed-brand-light"));
                push_img(dark.get(ctx), Some("kxed-brand-dark"));
            }
            None => push_img(light.get(ctx), None),
        }
        PreEscaped(out)
    })
}

/// 没配 logo 时的首字方块，占 logo 的位置：桌面折叠侧栏只留 logo，没有它品牌位就空了。
fn render_initial(name: &str, sink: &mut RenderSink<'_>) {
    let Some(first) = name.chars().find(|c| !c.is_whitespace()) else {
        return;
    };
    let upper: String = first.to_uppercase().collect();
    sink.buf.push_static("<span class=\"");
    sink.buf
        .push_attr_escaped(ElementKind::BRAND_INITIAL.default_classes());
    sink.buf.push_static("\" aria-hidden=\"true\">");
    sink.buf.push_escaped(&upper);
    sink.buf.push_static("</span>");
}
