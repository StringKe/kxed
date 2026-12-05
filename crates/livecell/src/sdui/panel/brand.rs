//! 品牌位：侧栏顶部的 logo 与产品名。带链接时整块是一个可点区域，没有链接时退回普通容器，避免渲染一个指向 `#` 的假链接。

use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure};
use crate::sdui::{Html, HtmlA, HtmlDiv, HtmlImg, HtmlSpan, ToHtml};

#[derive(Clone)]
pub struct Brand {
    name: Closure<String>,
    logo: Option<Closure<Html>>,
    wordmark: Option<Closure<Html>>,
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
    pub fn logo(mut self, logo: impl IntoClosure<Html>) -> Self {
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

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let name = self.name.get(ctx);
        let hidden = self.hidden_name.get(ctx) || self.wordmark.is_some();
        let logo = match &self.logo {
            Some(logo) => Some(
                HtmlSpan::new()
                    .class(ElementKind::BRAND_LOGO.default_classes())
                    .aria("hidden", "true")
                    .child(logo.get(ctx))
                    .to_html(),
            ),
            None => initial(&name),
        };
        let wordmark = self.wordmark.as_ref().map(|wordmark| {
            HtmlSpan::new()
                .class(ElementKind::BRAND_WORDMARK.default_classes())
                .aria("hidden", "true")
                .child(wordmark.get(ctx))
                .to_html()
        });
        let label = (!hidden).then(|| {
            HtmlSpan::new()
                .class(ElementKind::BRAND_NAME.default_classes())
                .child(Html::text(&name))
                .to_html()
        });
        let content = Html::fragment(logo.into_iter().chain(wordmark).chain(label));
        let frame = Frame {
            name: &name,
            hidden,
            wordmark: self.wordmark.is_some(),
        };
        let block = match &self.url {
            Some(url) => Self::link(&url.get(ctx), &frame, content),
            None => Self::plain(&frame, content),
        };
        block.style(crate::sdui::style!(file: "assets/panel-brand.css"))
    }

    fn plain(frame: &Frame<'_>, body: Html) -> Html {
        let mut block = HtmlDiv::new().class(ElementKind::BRAND.default_classes());
        if frame.hidden {
            block = block.aria("label", frame.name);
        }
        if frame.wordmark {
            block = block.data("kxed-wordmark", "");
        }
        block.child(body).to_html()
    }

    /// 品牌链接与正文链接走同一道 scheme 白名单，被拒的目标降级成不可导航的文本块，而不是留一个 `javascript:` 的 href。
    fn link(url: &str, frame: &Frame<'_>, body: Html) -> Html {
        if !crate::sdui::url::is_safe_href(url) {
            return Self::plain(frame, body);
        }
        let mut link = HtmlA::new()
            .class(ElementKind::BRAND.default_classes())
            .href(url)
            .data("livecell-navigate", "");
        if frame.hidden {
            link = link.aria("label", frame.name);
        }
        if frame.wordmark {
            link = link.data("kxed-wordmark", "");
        }
        link.child(body).to_html()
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
) -> Closure<Html> {
    Closure::new(move |ctx: &ClosureCtx<'_>| {
        let alt = alt.as_ref().map(|alt| alt.get(ctx)).unwrap_or_default();
        let image = |src: String, class: Option<&str>| {
            if !crate::sdui::url::is_safe_href(&src) {
                return Html::default();
            }
            let mut image = HtmlImg::new().src(src).alt(&alt).attr("decoding", "async");
            if let Some(class) = class {
                image = image.class(class);
            }
            image.to_html()
        };
        match &dark {
            Some(dark) => Html::fragment([
                image(light.get(ctx), Some("kxed-brand-light")),
                image(dark.get(ctx), Some("kxed-brand-dark")),
            ]),
            None => image(light.get(ctx), None),
        }
    })
}

/// 没配 logo 时的首字方块，占 logo 的位置：桌面折叠侧栏只留 logo，没有它品牌位就空了。
fn initial(name: &str) -> Option<Html> {
    let first = name.chars().find(|c| !c.is_whitespace())?;
    Some(
        HtmlSpan::new()
            .class(ElementKind::BRAND_INITIAL.default_classes())
            .aria("hidden", "true")
            .child(Html::text(&first.to_uppercase().collect::<String>()))
            .to_html(),
    )
}
