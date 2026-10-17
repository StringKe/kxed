//! 品牌位：侧栏顶部的 logo 与产品名。带链接时整块是一个可点区域，
//! 没有链接时退回普通容器，避免渲染一个指向 `#` 的假链接。

use crate::schema::{Closure, ClosureCtx, ElementKind, IntoClosure};
use crate::{Html, HtmlA, HtmlDiv, HtmlImg, HtmlSpan, ToHtml};

#[derive(Clone)]
pub struct Brand {
    name: Closure<String>,
    logo: Option<Closure<Html>>,
    url: Option<Closure<String>>,
    hidden_name: Closure<bool>,
}

impl Brand {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            name: name.into_closure(),
            logo: None,
            url: None,
            hidden_name: Closure::value(false),
        }
    }

    /// 自定义 logo 内容，inline SVG 与图片都可以。
    pub fn logo(mut self, logo: impl IntoClosure<Html>) -> Self {
        self.logo = Some(logo.into_closure());
        self
    }

    /// 用一张图片作为 logo。alt 留空是有意的：产品名紧跟其后，
    /// 重复朗读同一个名字对读屏用户只是噪音。
    pub fn logo_image(self, src: impl IntoClosure<String>, alt: impl IntoClosure<String>) -> Self {
        let src = src.into_closure();
        let alt = alt.into_closure();
        self.logo(move |ctx: &ClosureCtx<'_>| {
            let source = src.get(ctx);
            if !crate::url::is_safe_href(&source) {
                return Html::default();
            }
            HtmlImg::new()
                .src(source)
                .alt(alt.get(ctx))
                .attr("decoding", "async")
                .to_html()
        })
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

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let name = self.name.get(ctx);
        let hidden = self.hidden_name.get(ctx);
        let logo = self.logo.as_ref().map(|logo| {
            HtmlSpan::new()
                .class(ElementKind::BRAND_LOGO.default_classes())
                .aria("hidden", "true")
                .child(logo.get(ctx))
                .to_html()
        });
        let label = (!hidden).then(|| {
            HtmlSpan::new()
                .class(ElementKind::BRAND_NAME.default_classes())
                .child(Html::text(&name))
                .to_html()
        });
        let content = Html::fragment(logo.into_iter().chain(label));
        let block = match &self.url {
            Some(url) => Self::link(&url.get(ctx), &name, hidden, content),
            None => Self::plain(&name, hidden, content),
        };
        block.style(crate::style!(file: "assets/panel-navigation.css"))
    }

    fn plain(name: &str, hidden: bool, body: Html) -> Html {
        let mut block = HtmlDiv::new().class(ElementKind::BRAND.default_classes());
        if hidden {
            block = block.aria("label", name);
        }
        block.child(body).to_html()
    }

    /// 品牌链接与正文链接走同一道 scheme 白名单，被拒的目标降级成不可导航的文本块，
    /// 而不是留一个 `javascript:` 的 href。
    fn link(url: &str, name: &str, hidden: bool, body: Html) -> Html {
        if !crate::url::is_safe_href(url) {
            return Self::plain(name, hidden, body);
        }
        let mut link = HtmlA::new()
            .class(ElementKind::BRAND.default_classes())
            .href(url)
            .data("livecell-navigate", "");
        if hidden {
            link = link.aria("label", name);
        }
        link.child(body).to_html()
    }
}
