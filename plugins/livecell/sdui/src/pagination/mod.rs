//! Pagination：独立的分页组件，语义对齐 Mantine Pagination 与 Ant Design Pagination。
//! 页码、每页条数与总数都在服务端 `PaginationState` 里，浏览器只回传想去的页码或条数，
//! 事件在应用时钳制；可选把页码与条数同步进 URL。

mod component;
mod events;
pub(crate) mod markup;
mod range;
mod render;
mod state;
#[cfg(test)]
mod tests;

pub use component::{Pagination, PaginationTexts, MAX_PAGE_SIBLINGS};
pub use events::PaginationEvent;
pub use range::{page_items, PageItem};
pub use state::PaginationState;

use crate::schema::ElementKind;

/// 页码与条数在 field store 里的顶层命名空间，与 `$table`、`$list` 分开。
pub const PAGINATION_FIELD_ROOT: &str = "$pagination";

/// 页码与每页条数的键，store 路径与 URL 键共用。
pub const KEY_PAGE: &str = "page";
pub const KEY_PER_PAGE: &str = "per_page";

pub const PAGINATION: ElementKind = ElementKind::new("kxed-pagination");
pub const PAGINATION_ITEM: ElementKind = ElementKind::new("kxed-pagination-item");
