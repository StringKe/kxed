//! 链接：导航形态的 action，有文字链与按钮两种外观。缺省是文字链，不带尺寸与 variant，否则正文里的每个链接都会拿到按钮的内边距与字号；`button()`、`size` 或 `variant` 换成 `Button` 的同一套几何与状态。

use super::builders::{action_chrome_builders, action_hidden_label_builders};
use super::chrome::ActionChrome;
use crate::sdui::panel::RouteSkeleton;
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure, Size, Variant};
use crate::sdui::{AttrBagExt, RenderSink};

pub struct Link {
    chrome: ActionChrome,
    url: Closure<String>,
    external: Closure<bool>,
    target: Option<Closure<String>>,
    rel: Option<Closure<String>>,
    button: bool,
    skeleton: Option<RouteSkeleton>,
}

impl Link {
    pub fn make(label: impl IntoClosure<String>, url: impl IntoClosure<String>) -> Self {
        Self {
            chrome: ActionChrome::new(label),
            url: url.into_closure(),
            external: Closure::value(false),
            target: None,
            rel: None,
            button: false,
            skeleton: None,
        }
    }

    /// 站内导航在途时内容区的加载占位形状，不声明用通用页面形状。
    pub fn skeleton(mut self, skeleton: RouteSkeleton) -> Self {
        self.skeleton = Some(skeleton);
        self
    }

    /// 画成按钮，变体与颜色同 `Button`，默认主色实心。不画成按钮时是 Mantine Anchor 的外观：主色文字，悬停加下划线。
    pub fn button(mut self) -> Self {
        self.button = true;
        self
    }

    #[cfg(feature = "fly")]
    pub(crate) fn chrome(&self) -> &ActionChrome {
        &self.chrome
    }

    pub(crate) fn chrome_mut(&mut self) -> &mut ActionChrome {
        &mut self.chrome
    }

    pub(crate) fn is_danger(&self, ctx: &ClosureCtx<'_>) -> bool {
        self.chrome.is_danger(ctx)
    }

    /// 尺寸只属于按钮外观，设了即换成 `button()`。
    pub fn size(mut self, size: impl IntoClosure<Size>) -> Self {
        let size = size.into_closure();
        self.chrome.size = Closure::new(move |ctx| Some(size.get(ctx)));
        self.button()
    }

    /// variant 只属于按钮外观，设了即换成 `button()`；各变体简写同理。
    pub fn variant(mut self, variant: impl IntoClosure<Variant>) -> Self {
        let variant = variant.into_closure();
        self.chrome.variant = Closure::new(move |ctx| Some(variant.get(ctx)));
        self.button()
    }

    /// 中性按钮，对应 Mantine 的 `variant="default"`；方法名避开 `Default::default`。
    pub fn variant_default(self) -> Self {
        self.variant(Variant::Default)
    }

    pub fn outline(self) -> Self {
        self.variant(Variant::Outline)
    }

    pub fn subtle(self) -> Self {
        self.variant(Variant::Subtle)
    }

    pub fn transparent(self) -> Self {
        self.variant(Variant::Transparent)
    }

    pub fn white(self) -> Self {
        self.variant(Variant::White)
    }

    pub fn light(self) -> Self {
        self.variant(Variant::Light)
    }

    /// 禁用的链接不写 `href`，点击不导航，菜单方向键漫游跳过它。
    pub fn disabled(self) -> Self {
        self.disabled_if(true)
    }

    pub fn disabled_if(mut self, disabled: impl IntoClosure<bool>) -> Self {
        self.chrome.disabled = disabled.into_closure();
        self
    }

    pub fn url(mut self, url: impl IntoClosure<String>) -> Self {
        self.url = url.into_closure();
        self
    }

    /// 整页跳转，不走站内导航；仍在当前标签页打开，要新开标签页用 `open_in_new_tab()`。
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

    /// 当前行/页上下文下是否需要渲染此链接（`visible`/`hidden` 判定）。
    #[cfg(feature = "fly")]
    pub(crate) fn is_rendered(&self, ctx: &ClosureCtx<'_>) -> bool {
        self.chrome.is_rendered(ctx)
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        if !self.chrome.is_rendered(ctx) {
            return;
        }
        // 属性转义挡得住 breakout，挡不住 javascript: 这类 scheme：href 与 Redirect 是同一类外发链接，走同一道白名单，被拒的 URL 与禁用一样不写 href。
        let url = self.url.get(ctx);
        let navigable = !self.chrome.disabled.get(ctx) && crate::sdui::url::is_safe_href(&url);
        // 按钮外观不带 kxed-link：button-variants.css 的链接文字色与 buttons.css 的 hover 下划线会盖过按钮。
        let mut attrs = if self.button {
            self.chrome.styled_attributes(ctx, ElementKind::BUTTON)
        } else {
            self.chrome.attributes(ctx, ElementKind::LINK)
        };
        // <a> 不认 disabled：去掉 href 才真正不可导航，aria-disabled 给读屏与菜单漫游，data-kxed-disabled 给样式，忙碌态的 aria-disabled 因此不会画成禁用。
        attrs = match navigable {
            true => attrs.attr("href", url),
            false => attrs
                .aria("disabled", "true")
                .tabindex(-1)
                .data("kxed-disabled", ""),
        };
        if let Some(target) = &self.target {
            attrs = attrs.attr("target", target.get(ctx));
        }
        if let Some(rel) = &self.rel {
            attrs = attrs.attr("rel", rel.get(ctx));
        }
        if navigable && !self.external.get(ctx) {
            attrs = attrs.data("livecell-navigate", "");
            if let Some(skeleton) = &self.skeleton {
                attrs = attrs.data("kxed-skeleton", skeleton.token());
            }
        }
        self.chrome.wrap_tooltip(
            ctx,
            (
                crate::view! { <a ..attrs>{self.chrome.content(ctx)}</a> },
                &self.chrome.assets,
            ),
            sink,
        );
    }
}

action_chrome_builders!(Link);
action_hidden_label_builders!(Link);
