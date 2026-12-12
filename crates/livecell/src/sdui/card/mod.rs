//! Card：内容卡片容器。标题、extra 操作区、封面图、正文子 schema、底部操作与加载骨架共用一套外壳；`CardSection` 用于跳出卡片默认内边距、贴满卡片宽度的分区。

mod chrome;
mod section;
#[cfg(test)]
mod tests;

pub use chrome::Card;
pub use section::CardSection;

/// Card 样式表。只有用到本模块的组件时才随 `RenderSink` 上浮。
pub(crate) fn card_style() -> crate::sdui::Style {
    crate::sdui::style!(file: "assets/card.css")
}
