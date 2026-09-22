//! 链接：导航形态的 action。与按钮共用同一份 chrome，但不叠尺寸与 variant 的 class，
//! 否则正文里的每个链接都会拿到按钮的内边距与字号。

use super::builders::action_chrome_builders;
use super::chrome::ActionChrome;
use crate::schema::{Closure, ClosureCtx, ElementKind, IntoClosure};
use crate::{Html, HtmlA, ToHtml};

pub struct Link {
    chrome: ActionChrome,
    url: Closure<String>,
    external: Closure<bool>,
    target: Option<Closure<String>>,
    rel: Option<Closure<String>>,
}

impl Link {
    pub fn make(label: impl IntoClosure<String>, url: impl IntoClosure<String>) -> Self {
        Self {
            chrome: ActionChrome::new(label),
            url: url.into_closure(),
            external: Closure::value(false),
            target: None,
            rel: None,
        }
    }

    pub fn url(mut self, url: impl IntoClosure<String>) -> Self {
        self.url = url.into_closure();
        self
    }

    pub fn external(self) -> Self {
        self.external_if(true)
    }

    pub fn external_if(mut self, external: impl IntoClosure<bool>) -> Self {
        self.external = external.into_closure();
        self
    }

    pub fn target(mut self, target: impl IntoClosure<String>) -> Self {
        self.target = Some(target.into_closure());
        self
    }

    pub fn rel(mut self, rel: impl IntoClosure<String>) -> Self {
        self.rel = Some(rel.into_closure());
        self
    }

    /// 在新标签页打开，并补上 `noopener noreferrer` 断开对开启页的引用。
    pub fn open_in_new_tab(self) -> Self {
        self.target("_blank").rel("noopener noreferrer")
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        if !self.chrome.is_rendered(ctx) {
            return Html::default();
        }
        // 属性转义挡得住 breakout，挡不住 javascript: 这类 scheme：href 与 Redirect
        // 是同一类外发链接，走同一道白名单，被拒的 URL 降级成不可导航的 #。
        let url = self.url.get(ctx);
        let safe = crate::url::safe_href(&url);
        let mut link = HtmlA::new()
            .with_attributes(self.chrome.attributes(ctx, ElementKind::LINK))
            .href(if safe { url } else { "#".to_string() })
            .child(self.chrome.content(ctx));
        if !safe {
            link = link.attr("aria-disabled", "true");
        }
        if let Some(target) = &self.target {
            link = link.target(target.get(ctx));
        }
        if let Some(rel) = &self.rel {
            link = link.rel(rel.get(ctx));
        }
        if safe && !self.external.get(ctx) {
            link = link.data("livecell-navigate", "");
        }
        link.to_html().with_assets(&self.chrome.assets)
    }
}

action_chrome_builders!(Link);
