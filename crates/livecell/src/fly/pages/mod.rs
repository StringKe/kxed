//! Fly 自定义页面：`PageContract` + `FlyPage` 与 `PageBody` / `PageGrid` / `PageState`。
//! 覆盖配置表单页、多维度 Tab 表单+预览表页、只读摘要页、多卡片配置页与交互式调试工具页，无需伪造 `ResourceContract`。

mod body;
mod contract;
mod grid;
mod runtime;
mod runtime_actions;
mod runtime_refresh;
#[cfg(test)]
mod tests;
mod workbench;

pub use body::{PageBody, PageState};
pub use contract::PageContract;
pub use grid::PageGrid;
pub use runtime::FlyPage;
pub use workbench::{
    FormSubmitFuture, PageScope, PageTrigger, PageWorkbench, RefreshPlan, RefreshTarget,
};
