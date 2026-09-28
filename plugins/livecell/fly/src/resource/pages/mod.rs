mod create;
mod edit;
mod list;
mod view;

pub use create::{AfterCreate, CreatePage};
pub use edit::EditPage;
pub use list::{ListPage, RecordTarget};
pub use view::ViewPage;

use kxed_livecell_sdui::MountContext;

/// 失败页的重试入口重新进入同一地址，关联页面的父记录路径因此不会丢。
fn location(context: &MountContext<'_>) -> String {
    match context.query() {
        Some(query) if !query.is_empty() => format!("{}?{query}", context.path()),
        _ => context.path().to_string(),
    }
}
