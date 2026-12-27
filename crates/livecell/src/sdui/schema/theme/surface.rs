//! 容器外观：Section、Fieldset、Card、Collapse、Tabs 与 Infolist 共用的一组取值。

/// 容器自身的外框。`Auto` 在最外层按 `Card` 渲染，放进另一个卡片、浅底或自动容器后按 `Plain` 渲染，判定全部由 CSS 选择器完成，渲染期不传上下文。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Surface {
    /// 自动：最外层是卡片，嵌在其他容器里是无边框分组。
    #[default]
    Auto,
    /// 卡片：描边、圆角、浅阴影与内边距。
    Card,
    /// 无边框分组：没有描边、底色、阴影与外围内边距。
    Plain,
    /// 浅底填充：无描边，浅色底与圆角。
    Filled,
    /// 分块：只用于 `Collapse`，每个面板单独成块。其他容器上没有描边与底色。
    Separated,
}

impl Surface {
    /// 外观写在容器根元素的 `data-kxed-surface` 上，每个容器都写，含默认的 `auto`。
    pub const DATA: &'static str = "kxed-surface";

    pub const fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Card => "card",
            Self::Plain => "plain",
            Self::Filled => "filled",
            Self::Separated => "separated",
        }
    }
}
