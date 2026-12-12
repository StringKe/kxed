//! HTML5 编译期类型安全元素与属性校验体系（零运行时开销）。
//! `HtmlElement` 为开放 trait 允许扩展自定义属性，`GlobalAttributes` 覆盖 HTML5 全局属性。

/// 开放的 HTML 元素标记 trait：第三方插件 crate 可直接为其扩展自定义属性。
pub trait HtmlElement {}

/// 所有 HTML5 元素共享的全局属性校验桩（仅用于编译期 `const _: fn()` 校验，零运行期开销）。
pub trait GlobalAttributes: HtmlElement {
    fn id(&self) {}
    fn class(&self) {}
    fn style(&self) {}
    fn title(&self) {}
    fn lang(&self) {}
    fn dir(&self) {}
    fn hidden(&self) {}
    fn tabindex(&self) {}
    fn accesskey(&self) {}
    fn contenteditable(&self) {}
    fn draggable(&self) {}
    fn spellcheck(&self) {}
    fn translate(&self) {}
    fn autofocus(&self) {}
    fn inert(&self) {}
    fn inputmode(&self) {}
    fn enterkeyhint(&self) {}
    fn role(&self) {}
    fn slot(&self) {}
    fn part(&self) {}
    fn popover(&self) {}
    fn nonce(&self) {}
    fn autocapitalize(&self) {}
    fn is(&self) {}
    fn itemscope(&self) {}
    fn itemtype(&self) {}
    fn itemprop(&self) {}
    fn itemid(&self) {}
    fn itemref(&self) {}
    fn exportparts(&self) {}
    fn virtualkeyboardpolicy(&self) {}
    fn writingsuggestions(&self) {}
}

impl<T: HtmlElement> GlobalAttributes for T {}

macro_rules! define_elements {
    ($( $name:ident $( { $( $attr:ident ),* $(,)? } )? ),* $(,)?) => {
        $(
            #[derive(Clone, Copy, Debug, Default)]
            pub struct $name;

            impl HtmlElement for $name {}

            $(
                impl $name {
                    $(
                        #[inline]
                        pub fn $attr(&self) {}
                    )*
                }
            )?
        )*
    };
}

macro_rules! define_svg_elements {
    ($( $name:ident $( { $( $attr:ident ),* $(,)? } )? ),* $(,)?) => {
        $(
            #[derive(Clone, Copy, Debug, Default)]
            pub struct $name;

            impl HtmlElement for $name {}

            impl $name {
                #[inline] pub fn fill(&self) {}
                #[inline] pub fn fill_opacity(&self) {}
                #[inline] pub fn fill_rule(&self) {}
                #[inline] pub fn stroke(&self) {}
                #[inline] pub fn stroke_width(&self) {}
                #[inline] pub fn stroke_opacity(&self) {}
                #[inline] pub fn stroke_linecap(&self) {}
                #[inline] pub fn stroke_linejoin(&self) {}
                #[inline] pub fn stroke_dasharray(&self) {}
                #[inline] pub fn stroke_dashoffset(&self) {}
                #[inline] pub fn stroke_miterlimit(&self) {}
                #[inline] pub fn opacity(&self) {}
                #[inline] pub fn transform(&self) {}
                #[inline] pub fn clip_path(&self) {}
                #[inline] pub fn clip_rule(&self) {}
                #[inline] pub fn mask(&self) {}
                #[inline] pub fn filter(&self) {}
                #[inline] pub fn color(&self) {}
                #[inline] pub fn visibility(&self) {}
                #[inline] pub fn display(&self) {}
                #[inline] pub fn cursor(&self) {}
                #[inline] pub fn pointer_events(&self) {}
                #[inline] pub fn vector_effect(&self) {}
                #[inline] pub fn shape_rendering(&self) {}
                #[inline] pub fn text_anchor(&self) {}
                #[inline] pub fn dominant_baseline(&self) {}
                #[inline] pub fn font_size(&self) {}
                #[inline] pub fn font_weight(&self) {}
                #[inline] pub fn font_family(&self) {}
                #[inline] pub fn letter_spacing(&self) {}
                $(
                    $(
                        #[inline]
                        pub fn $attr(&self) {}
                    )*
                )?
            }
        )*
    };
}

mod html;
mod html_extra;
mod svg;

pub use html::*;
pub use html_extra::*;
pub use svg::*;
