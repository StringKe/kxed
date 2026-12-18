//! 主导航放在哪里：`side`、`top` 或 `mix`。
//! 取值写在骨架根节点的 `data-kxed-layout` 上，网格与导航摆放全部由 CSS 按它切换。

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NavigationMode {
    /// 主导航在左侧栏，顶栏放面包屑与工具区。
    #[default]
    Side,
    /// 主导航横排在顶栏，没有侧栏；48rem 以下收进抽屉（`width < 48rem`）。
    Top,
    /// 顶栏放一级（导航分组与无标题分组的条目），侧栏只放当前一级下的条目。
    Mix,
}

impl NavigationMode {
    pub const fn token(self) -> &'static str {
        match self {
            Self::Side => "side",
            Self::Top => "top",
            Self::Mix => "mix",
        }
    }
}
