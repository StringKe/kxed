//! 位置默认随上下文向下传：渲染表格行内动作、页头动作区的容器写入，位置上直接摆放的按钮读取；浮层面板与菜单不在这个位置上，渲染内容前清掉。

use super::ClosureCtx;
use crate::sdui::PositionDefault;

impl ClosureCtx<'_> {
    /// 进入某个位置：之后渲染的按钮类控件没写变体或尺寸时取 `position`。
    #[must_use]
    pub const fn at_position(mut self, position: PositionDefault) -> Self {
        self.position = Some(position);
        self
    }

    /// 离开位置：浮层面板、下拉菜单等内容不继承触发它的那个位置的默认。
    #[must_use]
    pub const fn without_position(mut self) -> Self {
        self.position = None;
        self
    }

    pub const fn position(&self) -> Option<PositionDefault> {
        self.position
    }
}
