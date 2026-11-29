//! 站点页面。全部页面只读：唯一的事件是顶栏搜索框的输入。

pub mod components;
pub mod docs;
pub mod examples;
mod features;
pub mod home;
mod landing;
mod live;
pub mod missing;

use crate::catalog::Catalog;
use crate::library::{Library, SiteSearch};
use crate::live::Backend;
use kxed::plugins::livecell::sdui::{
    ComponentEvent, EventCtx, GlobalSearchState, LiveError, LiveResult,
};
use std::sync::Arc;

#[derive(Clone)]
pub struct Site {
    pub library: Arc<Library>,
    pub catalog: Arc<Catalog>,
    pub backend: Backend,
    /// 在线演示站，首页与示例页都从这里取地址。
    pub demos: Arc<Vec<crate::config::Demo>>,
}

impl Site {
    pub fn search(&self) -> GlobalSearchState {
        GlobalSearchState::new("site", SiteSearch(self.library.clone()))
    }
}

/// 首页、落地页、特性展示与页脚按仓库路径链接的全部文档。
pub fn linked() -> impl Iterator<Item = &'static str> {
    home::linked()
        .chain(landing::linked())
        .chain(features::linked())
        .chain(live::linked())
        .chain(crate::layout::footer_links())
        .chain(crate::layout::search_links())
}

pub async fn search_event(
    search: &mut GlobalSearchState,
    event: ComponentEvent,
    ctx: &mut EventCtx<'_>,
) -> LiveResult {
    let viewer = ctx.viewer().clone();
    if search.handle_event(&event, &viewer).await.is_applied() {
        return Ok(());
    }
    Err(LiveError::not_found(format!(
        "unknown event {}",
        event.target
    )))
}
