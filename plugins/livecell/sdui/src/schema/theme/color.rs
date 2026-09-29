//! 语义色 token。class 只表达语义，角色外观由 CSS 组合选择器决定
//! (`.kxed-button.kxed-color-primary`)，因此 button、badge、icon、stat 与 chart
//! 复用同一份语义色，不再各写一套 `kxed-button-*` 角色耦合 class。

/// 语义色：`class` 写进 HTML，`css_var` 供必须直接取色的场合使用 (SVG stroke、inline style)。
/// 内置语义色是下面的关联常量；产品用 `custom` 注册自己的语义名，
/// 主题只需为新 class 与新阶变量补样式，不必改动本类型。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Color {
    class: &'static str,
    var: &'static str,
    text: &'static str,
}

impl Color {
    /// 注册一个语义色。`class` 是它在 HTML 上的语义 class，
    /// 直接取色的场合退回 `currentcolor`，需要精确取色时再用 `with_var` 指定。
    pub const fn custom(class: &'static str) -> Self {
        Self {
            class,
            var: "currentcolor",
            text: "currentcolor",
        }
    }

    /// 指定直接取色时写进 inline style 的 CSS 值，同时作为文字色的默认值。该值来自主题作者的固定字面量，
    /// 不经用户输入，因此调用方拼进 style 属性时不需要再过滤。
    pub const fn with_var(self, var: &'static str) -> Self {
        Self {
            class: self.class,
            var,
            text: var,
        }
    }

    /// 指定作文字色时的 CSS 值。图形色的档位在白底上常达不到 WCAG AA，文字要换到更深的一档。
    pub const fn with_text(self, text: &'static str) -> Self {
        Self {
            class: self.class,
            var: self.var,
            text,
        }
    }

    /// 语义 class。角色样式写成 `.kxed-<role>.kxed-color-<name>` 的组合选择器，
    /// 新增语义色只要补一条 `.kxed-color-<name>` 变量块就能进入全部角色。
    pub const fn class(self) -> &'static str {
        self.class
    }

    /// 直接取色用的 CSS 值，写进 inline style 或 SVG 呈现属性。
    pub const fn css_var(self) -> &'static str {
        self.var
    }

    /// 写成文字颜色时的 CSS 值，在亮暗两套配色下都满足 WCAG AA。
    pub const fn text_var(self) -> &'static str {
        self.text
    }
}

/// 内置语义色：与 `color.css` 的 `.kxed-color-*` 变量块和 `--kxed-*` 阶变量一一对应。
/// 常量名保持 PascalCase，使既有的 `Color::Primary` 写法在类型从 enum 换成 newtype 后仍然成立。
#[allow(non_upper_case_globals)]
impl Color {
    pub const Primary: Self = Self::custom("kxed-color-primary")
        .with_var("var(--kxed-primary)")
        .with_text("var(--kxed-primary-text)");
    pub const Gray: Self = Self::custom("kxed-color-gray").with_var("var(--kxed-muted)");
    pub const Success: Self = Self::custom("kxed-color-success")
        .with_var("var(--kxed-success)")
        .with_text("var(--kxed-success-text)");
    pub const Warning: Self = Self::custom("kxed-color-warning")
        .with_var("var(--kxed-warning)")
        .with_text("var(--kxed-warning-text)");
    pub const Danger: Self = Self::custom("kxed-color-danger")
        .with_var("var(--kxed-danger)")
        .with_text("var(--kxed-danger-text)");
    pub const Info: Self = Self::custom("kxed-color-info")
        .with_var("var(--kxed-info)")
        .with_text("var(--kxed-info-text)");
    /// 中性外观（Mantine default variant）：次要按钮、取消与表头操作用它，`Gray` 是有色阶的灰。
    pub const Default: Self = Self::custom("kxed-color-default").with_var("var(--kxed-text)");
    pub const Dark: Self = Self::custom("kxed-color-dark")
        .with_var("var(--kxed-dark-6)")
        .with_text("var(--kxed-dark-text)");
    pub const Red: Self = Self::custom("kxed-color-red")
        .with_var("var(--kxed-red-6)")
        .with_text("var(--kxed-red-text)");
    pub const Pink: Self = Self::custom("kxed-color-pink")
        .with_var("var(--kxed-pink-6)")
        .with_text("var(--kxed-pink-text)");
    pub const Grape: Self = Self::custom("kxed-color-grape")
        .with_var("var(--kxed-grape-6)")
        .with_text("var(--kxed-grape-text)");
    pub const Violet: Self = Self::custom("kxed-color-violet")
        .with_var("var(--kxed-violet-6)")
        .with_text("var(--kxed-violet-text)");
    pub const Indigo: Self = Self::custom("kxed-color-indigo")
        .with_var("var(--kxed-indigo-6)")
        .with_text("var(--kxed-indigo-text)");
    pub const Blue: Self = Self::custom("kxed-color-blue")
        .with_var("var(--kxed-blue-6)")
        .with_text("var(--kxed-blue-text)");
    pub const Cyan: Self = Self::custom("kxed-color-cyan")
        .with_var("var(--kxed-cyan-6)")
        .with_text("var(--kxed-cyan-text)");
    pub const Teal: Self = Self::custom("kxed-color-teal")
        .with_var("var(--kxed-teal-6)")
        .with_text("var(--kxed-teal-text)");
    pub const Green: Self = Self::custom("kxed-color-green")
        .with_var("var(--kxed-green-6)")
        .with_text("var(--kxed-green-text)");
    pub const Lime: Self = Self::custom("kxed-color-lime")
        .with_var("var(--kxed-lime-6)")
        .with_text("var(--kxed-lime-text)");
    pub const Yellow: Self = Self::custom("kxed-color-yellow")
        .with_var("var(--kxed-yellow-6)")
        .with_text("var(--kxed-yellow-text)");
    pub const Orange: Self = Self::custom("kxed-color-orange")
        .with_var("var(--kxed-orange-6)")
        .with_text("var(--kxed-orange-text)");
}
