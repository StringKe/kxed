//! Panel 顶栏的通知中心：铃铛按钮带未读数，点开右侧 Drawer 分页列出站内信，可以逐条或全部标为已读。
//! Fly 不依赖 notify plugin，数据经 [`PanelNotificationSource`] 取得；kxed facade 在 `livecell-fly` 与 `notify` 下用站内信实现它。

mod inbox;
mod render;

pub(super) use inbox::Inbox;

use crate::ResourceError;
use kxed_livecell_sdui::{ComponentFuture, Text, Viewer};
use std::time::SystemTime;

/// 一条站内信的显示内容。`title` 是列表里的一行标题，`body` 是可选的说明，`url` 是可选的「查看」链接。
/// 站内信写入时不知道读者的语言，`Text::Message` 存目录 key，打开 Drawer 时按页面语言取文案（先应用目录，再 Fly 内置目录）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelNotification {
    pub id: String,
    pub title: Text,
    pub body: Option<Text>,
    pub url: Option<String>,
    /// 第一次标为已读的时刻，未读时为 `None`。
    pub read_at: Option<SystemTime>,
    pub created_at: SystemTime,
}

/// 新的在前的一页。`next` 是下一页的不透明游标，原样交回 [`PanelNotificationSource::page`]；为 `None` 时已读完。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PanelNotificationPage {
    pub notifications: Vec<PanelNotification>,
    pub next: Option<String>,
}

/// 通知中心的数据面。每个方法都收可信 `Viewer`，实现只读写这个 viewer 自己的站内信，别人的通知读不到、也标不了。
/// 存储不可用或超时是 `Failed`；`mark_read` 的 id 不属于这个 viewer、不存在或已读时返回 `Ok(false)`。
pub trait PanelNotificationSource: Send + Sync + 'static {
    fn unread_count<'a>(
        &'a self,
        viewer: &'a Viewer,
    ) -> ComponentFuture<'a, Result<u64, ResourceError>>;

    /// 第一页 `after` 为 `None`，之后传上一页的 `next`；`limit` 在 1..=100。
    fn page<'a>(
        &'a self,
        viewer: &'a Viewer,
        after: Option<&'a str>,
        limit: usize,
    ) -> ComponentFuture<'a, Result<PanelNotificationPage, ResourceError>>;

    fn mark_read<'a>(
        &'a self,
        viewer: &'a Viewer,
        id: &'a str,
    ) -> ComponentFuture<'a, Result<bool, ResourceError>>;

    /// 返回标为已读的条数。
    fn mark_all_read<'a>(
        &'a self,
        viewer: &'a Viewer,
    ) -> ComponentFuture<'a, Result<u64, ResourceError>>;

    /// 这个 viewer 有新通知时发布的 Livecell topic，Panel 页面在 mount 时订阅它，收到消息就重取未读数，打开着的 Drawer 同时重取第一页。
    /// 缺省 `None`：不实时刷新，只在进入页面、打开 Drawer 与标记已读时重取。
    fn topic(&self, _viewer: &Viewer) -> Option<String> {
        None
    }
}
