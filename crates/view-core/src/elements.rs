//! HTML5 编译期类型安全元素与属性校验体系（零运行时开销）。
//!
//! - `HtmlElement` 为开放 trait，允许第三方插件 crate 通过 blanket impl 自由扩展自定义属性，
//!   避免密封 trait 锁死生态。
//! - `GlobalAttributes` 覆盖全量 HTML5 全局属性，各标准元素 marker struct 提供特化属性校验桩。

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

define_elements!(
    Html { xmlns },
    Head,
    Title,
    Base { href, target },
    Link { href, rel, media, hreflang, r#type, sizes, r#as, crossorigin, integrity, referrerpolicy, fetchpriority },
    Meta { name, content, charset, http_equiv, property },
    Style { media, r#type },
    Body,
    Header,
    Footer,
    Main,
    Nav,
    Section,
    Article,
    Aside,
    H1,
    H2,
    H3,
    H4,
    H5,
    H6,
    Hgroup,
    Address,
    Div,
    Span,
    P,
    Hr,
    Pre,
    Blockquote { cite },
    Ol { reversed, start, r#type },
    Ul,
    Menu,
    Li { value },
    Dl,
    Dt,
    Dd,
    Figure,
    Figcaption,
    A { href, target, download, ping, rel, hreflang, r#type, referrerpolicy },
    Em,
    Strong,
    Small,
    S,
    Cite,
    Q { cite },
    Dfn,
    Abbr,
    Ruby,
    Rt,
    Rp,
    Data { value },
    Time { datetime },
    Code,
    Var,
    Samp,
    Kbd,
    Sub,
    Sup,
    I,
    B,
    U,
    Mark,
    Bdi,
    Bdo,
    Br,
    Wbr,
    Ins { cite, datetime },
    Del { cite, datetime },
    Picture,
    Source { r#type, src, srcset, sizes, media, width, height },
    Img { alt, src, srcset, sizes, crossorigin, usemap, ismap, width, height, referrerpolicy, decoding, loading, fetchpriority },
    Iframe { src, srcdoc, name, sandbox, allow, allowfullscreen, width, height, referrerpolicy, loading },
    Embed { src, r#type, width, height },
    Object { data, r#type, name, form, width, height },
    Video { src, crossorigin, poster, preload, autoplay, playsinline, r#loop, muted, controls, width, height },
    Audio { src, crossorigin, preload, autoplay, r#loop, muted, controls },
    Track { kind, src, srclang, label, default },
    Map { name },
    Area { alt, coords, shape, href, target, download, ping, rel, referrerpolicy },
    Table,
    Caption,
    Colgroup { span },
    Col { span },
    Tbody,
    Thead,
    Tfoot,
    Tr,
    Td { colspan, rowspan, headers },
    Th { colspan, rowspan, headers, scope, abbr },
    Form { accept_charset, action, autocomplete, enctype, method, name, novalidate, target, rel },
    Label { r#for },
    Input {
        accept, alt, autocomplete, checked, dirname, disabled, form, formaction, formenctype,
        formmethod, formnovalidate, formtarget, height, list, max, maxlength, min, minlength,
        multiple, name, pattern, placeholder, popovertarget, popovertargetaction, readonly,
        required, size, src, step, r#type, value, width
    },
    Button {
        disabled, form, formaction, formenctype, formmethod, formnovalidate, formtarget,
        name, popovertarget, popovertargetaction, r#type, value
    },
    Select { autocomplete, disabled, form, multiple, name, required, size },
    Datalist,
    Optgroup { disabled, label },
    OptionEl { disabled, label, selected, value },
    Textarea {
        autocomplete, cols, dirname, disabled, form, maxlength, minlength, name,
        placeholder, readonly, required, rows, wrap
    },
    Output { r#for, form, name },
    Progress { value, max },
    Meter { value, min, max, low, high, optimum },
    Fieldset { disabled, form, name },
    Legend,
    Details { open, name },
    Summary,
    Dialog { open },
    Script { src, r#type, nomodule, r#async, defer, crossorigin, integrity, referrerpolicy, fetchpriority },
    Noscript,
    Template { shadowrootmode },
    Slot { name },
    Canvas { width, height },
    Svg { xmlns, viewbox, width, height, fill, stroke, stroke_width, stroke_linecap, stroke_linejoin, preserveaspectratio },
    Path { d, fill, stroke, stroke_width, stroke_linecap, stroke_linejoin, fill_rule, clip_rule, transform },
    Circle { cx, cy, r, fill, stroke, stroke_width },
    Rect { x, y, width, height, rx, ry, fill, stroke, stroke_width },
    Line { x1, y1, x2, y2, stroke, stroke_width },
    G { fill, stroke, transform },
    Defs,
    Use { href, x, y, width, height },
);
