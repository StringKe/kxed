//! 关闭、移除与清除键的唯一渲染入口，几何、颜色与状态照 Mantine 9.9.1 CloseButton（样式在 `assets/buttons.css`）。
//! 它是渲染函数而不是 SDUI 组件：Modal、通知、标签、输入框清除键等各处把定位 class 与点击行为经 `extra` 传进来。

use crate::sdui::schema::Size;
use crate::sdui::{icons, view, AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr};

/// 与 Mantine CloseButton 的两种 variant 同名同义：`Subtle` 悬停出浅底，`Transparent` 不出底色。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CloseVariant {
    #[default]
    Subtle,
    Transparent,
}

/// 渲染 `<button type="button" class="kxed-close-button …">`，里面是对读屏隐藏的叉号。
/// `label` 写进 `aria-label`；`extra` 的 class 追加在 `kxed-close-button` 之后，其余属性原样合并（点击行为、`disabled`、`tabindex` 等）。
/// 输入框里的清除键取输入框的同名档（xs 对 18、sm 对 22，依此类推），不单独指定。
pub fn close_button(
    label: impl Into<String>,
    size: Size,
    variant: CloseVariant,
    extra: AttrBag,
) -> impl RenderSsr {
    let attrs = base_attrs(size, variant)
        .attr("type", "button")
        .aria("label", label)
        .merge(&extra);
    Lazy::new(move |sink: &mut RenderSink<'_>| {
        let attrs = &attrs;
        sink.render(view! { <button ..attrs>{icon()}</button> });
    })
}

/// 清除动作是一次导航（`href`）时用 `<a>`，外观与 `close_button` 相同。
pub(crate) fn close_link(
    label: impl Into<String>,
    size: Size,
    variant: CloseVariant,
    extra: AttrBag,
) -> impl RenderSsr {
    let attrs = base_attrs(size, variant).aria("label", label).merge(&extra);
    Lazy::new(move |sink: &mut RenderSink<'_>| {
        let attrs = &attrs;
        sink.render(view! { <a ..attrs>{icon()}</a> });
    })
}

fn base_attrs(size: Size, variant: CloseVariant) -> AttrBag {
    // Sm 也写属性：CloseButton 的默认档是 md，CSS 里不带属性的默认块取 md，与通用 `Size::data_value` 的 sm 默认不同。
    let attrs = AttrBag::new()
        .class("kxed-close-button")
        .data(Size::DATA, tier(size).name());
    match variant {
        CloseVariant::Subtle => attrs,
        CloseVariant::Transparent => attrs.data("variant", "transparent"),
    }
}

/// CloseButton 没有紧凑档，紧凑档取同名的常规档。
const fn tier(size: Size) -> Size {
    match size {
        Size::CompactXs => Size::Xs,
        Size::CompactSm => Size::Sm,
        Size::CompactMd => Size::Md,
        Size::CompactLg => Size::Lg,
        Size::CompactXl => Size::Xl,
        other => other,
    }
}

fn icon() -> impl RenderSsr {
    view! {
        <span class="kxed-close-icon" aria-hidden="true">{icons::x()}</span>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn html(view: impl RenderSsr) -> String {
        crate::sdui::strip_kx_anchors(&crate::sdui::render_to_string(|sink| view.render_to(sink)))
    }

    #[test]
    fn writes_the_tier_on_every_size_and_marks_only_the_transparent_variant() {
        let sm = html(close_button(
            "Close",
            Size::Sm,
            CloseVariant::Subtle,
            AttrBag::new(),
        ));
        assert!(sm.starts_with("<button "), "{sm}");
        assert!(sm.contains("data-kxed-size=\"sm\""), "{sm}");
        assert!(sm.contains("type=\"button\""), "{sm}");
        assert!(sm.contains("aria-label=\"Close\""), "{sm}");
        assert!(!sm.contains("data-variant"), "{sm}");
        let xl = html(close_button(
            "Close",
            Size::Xl,
            CloseVariant::Transparent,
            AttrBag::new(),
        ));
        assert!(xl.contains("data-kxed-size=\"xl\""), "{xl}");
        assert!(xl.contains("data-variant=\"transparent\""), "{xl}");
        let compact = html(close_button(
            "Close",
            Size::CompactXs,
            CloseVariant::Subtle,
            AttrBag::new(),
        ));
        assert!(compact.contains("data-kxed-size=\"xs\""), "{compact}");
    }

    #[test]
    fn extra_appends_classes_and_keeps_its_other_attributes() {
        let extra = AttrBag::new()
            .class("kxed-modal-close")
            .attr("x-on:click", "kxedSet(false)")
            .tabindex(-1)
            .boolean("disabled", true);
        let out = html(close_button("Close", Size::Md, CloseVariant::Subtle, extra));
        assert!(
            out.contains("class=\"kxed-close-button kxed-modal-close\""),
            "{out}"
        );
        assert!(out.contains("x-on:click=\"kxedSet(false)\""), "{out}");
        assert!(out.contains("tabindex=\"-1\""), "{out}");
        assert!(out.contains(" disabled"), "{out}");
    }

    #[test]
    fn the_icon_is_hidden_from_assistive_technology() {
        let out = html(close_button(
            "Close",
            Size::Md,
            CloseVariant::Subtle,
            AttrBag::new(),
        ));
        assert!(
            out.contains("<span class=\"kxed-close-icon\" aria-hidden=\"true\"><svg "),
            "{out}"
        );
        let link = html(close_link(
            "Clear",
            Size::Xs,
            CloseVariant::Subtle,
            AttrBag::new().attr("href", "/x"),
        ));
        assert!(link.starts_with("<a "), "{link}");
        assert!(!link.contains("type=\"button\""), "{link}");
        assert!(link.contains("href=\"/x\""), "{link}");
        assert!(link.contains("class=\"kxed-close-icon\""), "{link}");
    }

    #[test]
    fn runtime_built_close_buttons_draw_the_same_glyph_as_the_server() {
        let glyph = icons::x();
        for (bundle, js) in [
            ("runtime.js", crate::RUNTIME_JS),
            (
                "kxed-form-widgets.js",
                include_str!("../../assets/kxed-form-widgets.js"),
            ),
        ] {
            assert!(
                js.contains(glyph.as_str()),
                "{bundle} lost {}",
                glyph.as_str()
            );
        }
    }
}
