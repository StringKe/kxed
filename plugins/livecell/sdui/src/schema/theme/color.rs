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
}

impl Color {
    /// 注册一个语义色。`class` 是它在 HTML 上的语义 class，
    /// 直接取色的场合退回 `currentcolor`，需要精确取色时再用 `with_var` 指定。
    pub const fn custom(class: &'static str) -> Self {
        Self {
            class,
            var: "currentcolor",
        }
    }

    /// 指定直接取色时写进 inline style 的 CSS 值。该值来自主题作者的固定字面量，
    /// 不经用户输入，因此调用方拼进 style 属性时不需要再过滤。
    pub const fn with_var(self, var: &'static str) -> Self {
        Self {
            class: self.class,
            var,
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
}

/// 内置语义色：与 `color.css` 的 `.kxed-color-*` 变量块和 `--kxed-*` 阶变量一一对应。
/// 常量名保持 PascalCase，使既有的 `Color::Primary` 写法在类型从 enum 换成 newtype 后仍然成立。
#[allow(non_upper_case_globals)]
impl Color {
    pub const Primary: Self = Self::custom("kxed-color-primary").with_var("var(--kxed-primary)");
    pub const Gray: Self = Self::custom("kxed-color-gray").with_var("var(--kxed-muted)");
    pub const Success: Self = Self::custom("kxed-color-success").with_var("var(--kxed-success)");
    pub const Warning: Self = Self::custom("kxed-color-warning").with_var("var(--kxed-warning)");
    pub const Danger: Self = Self::custom("kxed-color-danger").with_var("var(--kxed-danger)");
    pub const Info: Self = Self::custom("kxed-color-info").with_var("var(--kxed-info)");
}
