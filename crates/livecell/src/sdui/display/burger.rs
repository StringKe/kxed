//! Burger：对齐 Mantine Burger 的三线菜单键，展开时变成 X。外观由 `data-kxed-size` 与内层的 `data-opened` 驱动样式表。

use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, Size};
use crate::sdui::{AttrBag, AttrBagExt, RenderSsr, stylesheet, view};

fn burger_style() -> crate::sdui::Style {
    crate::sdui::style!(file: "assets/burger.css")
}

pub struct Burger {
    label: Closure<String>,
    size: Closure<Size>,
    opened: Closure<bool>,
    /// 调用方追加到 `<button>` 上的属性（定位类、`aria-controls`、Alpine 事件等）。
    root: AttrBag,
    /// 展开态由 Alpine 表达式驱动时的表达式；静态 `opened` 对它无效。
    opened_binding: Option<&'static str>,
}

impl Burger {
    /// `aria_label` 是按钮的可访问名称，图标本身没有文字。
    pub fn make(aria_label: impl IntoClosure<String>) -> Self {
        Self {
            label: aria_label.into_closure(),
            // 默认档照 Mantine Burger 取 md，不随 kxed 的 Sm 默认。
            size: Closure::value(Size::Md),
            opened: Closure::value(false),
            root: AttrBag::new(),
            opened_binding: None,
        }
    }

    pub fn size(mut self, size: impl IntoClosure<Size>) -> Self {
        self.size = size.into_closure();
        self
    }

    /// 展开态：线条画成 X。
    pub fn opened(self) -> Self {
        self.opened_if(true)
    }

    pub fn opened_if(mut self, opened: impl IntoClosure<bool>) -> Self {
        self.opened = opened.into_closure();
        self
    }

    /// 展开态跟随 Alpine 表达式，与 `aria-expanded` 绑同一个状态。
    pub(crate) fn bind_opened(mut self, expression: &'static str) -> Self {
        self.opened_binding = Some(expression);
        self
    }

    pub(crate) fn root_attrs(mut self, attrs: AttrBag) -> Self {
        self.root = attrs;
        self
    }

    pub(super) fn view<'a>(&'a self, ctx: &'a ClosureCtx<'_>) -> impl RenderSsr + 'a {
        let mut root = self
            .size
            .get(ctx)
            .apply(AttrBag::new().class("kxed-burger"))
            .attr("type", "button")
            .aria("label", self.label.get(ctx));
        let static_opened = self.opened_binding.is_none().then(|| self.opened.get(ctx));
        if let Some(opened) = static_opened {
            root = root.aria("expanded", if opened { "true" } else { "false" });
        }
        let root = root.merge(&self.root);
        let lines = AttrBag::new()
            .class("kxed-burger-lines")
            .aria("hidden", "true");
        let lines = match self.opened_binding {
            Some(expression) => lines.attr("x-bind:data-opened", expression),
            None => lines.boolean("data-opened", static_opened.unwrap_or(false)),
        };
        let body = view! {
            <button ..&root>
                <span ..&lines></span>
            </button>
        };
        (body, stylesheet(burger_style()))
    }
}
