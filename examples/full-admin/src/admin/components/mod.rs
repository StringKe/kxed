//! 组件演示：业务页里没有合适位置的 SDUI 组件集中在这一组，每页用店铺的真实数据举例。

mod data;
mod display;
mod inputs;

use super::page::PageCtx;
use kxed::plugins::livecell::fly::Panel;

pub fn register(panel: Panel, ctx: &PageCtx) -> Panel {
    let (shown, input, take) = (ctx.clone(), ctx.clone(), ctx.clone());
    panel
        .page(
            display::PATH,
            super::label("展示组件", "tag"),
            move || display::Display::new(shown.clone()),
        )
        .page(
            inputs::PATH,
            super::label("输入组件", "grid"),
            move || inputs::Inputs::new(input.clone()),
        )
        .page(
            data::PATH,
            super::label("盘点清单", "layers"),
            move || data::Stocktake::new(take.clone()),
        )
}
