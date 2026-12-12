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
    Search,
    Dialog { open, closedby },
    Script { src, r#type, nomodule, r#async, defer, crossorigin, integrity, referrerpolicy, fetchpriority, blocking, charset },
    Noscript,
    Template { shadowrootmode },
    Slot { name },
    Canvas { width, height },
);

define_svg_elements!(
    Svg { xmlns, viewbox, width, height, x, y, preserveaspectratio, version, focusable },
    Path { d, pathlength },
    Circle { cx, cy, r, pathlength },
    Ellipse { cx, cy, rx, ry, pathlength },
    Rect { x, y, width, height, rx, ry, pathlength },
    Line { x1, y1, x2, y2, pathlength },
    Polyline { points, pathlength },
    Polygon { points, pathlength },
    G,
    Defs,
    LinearGradient { x1, y1, x2, y2, gradientunits, gradienttransform, spreadmethod, href },
    RadialGradient { cx, cy, r, fx, fy, fr, gradientunits, gradienttransform, spreadmethod, href },
    Stop { offset, stop_color, stop_opacity },
    ClipPath { clippathunits },
    Mask { x, y, width, height, maskunits, maskcontentunits, mask_type },
    Use { href, x, y, width, height },
    Symbol { viewbox, width, height, x, y, preserveaspectratio, refx, refy },
    Text { x, y, dx, dy, rotate, textlength, lengthadjust },
    Tspan { x, y, dx, dy, rotate, textlength, lengthadjust },
    ForeignObject { x, y, width, height },
    Desc,
    Image { href, x, y, width, height, preserveaspectratio, crossorigin },
    Pattern { x, y, width, height, viewbox, preserveaspectratio, patternunits, patterncontentunits, patterntransform, href },
    Marker { viewbox, preserveaspectratio, refx, refy, markerunits, markerwidth, markerheight, orient },
    Filter { x, y, width, height, filterunits, primitiveunits },
);
