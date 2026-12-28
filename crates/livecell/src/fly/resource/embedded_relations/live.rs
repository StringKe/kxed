//! 内嵌关联子表的实时流、Topic 广播与 `schema_state` 透传。

use super::EmbeddedRelationsState;
use crate::runtime::TopicMessage;
use crate::sdui::{ComponentBox, EventCtx, LiveResult, StreamItem, StreamSpec, Viewer};
use serde_json::Value;

impl<O: Clone + Send + Sync + 'static> EmbeddedRelationsState<O> {
    /// 聚合当前激活子表的流，并统一加 `rel:<slug>:` 前缀防止与父页或其他子表碰撞。
    pub(crate) fn streams(&self) -> Vec<StreamSpec> {
        let Some(slug) = self.tabs.get(self.active).map(|tab| tab.slug.as_str()) else {
            return Vec::new();
        };
        let Some(child) = self.mounted.get(self.active).and_then(Option::as_ref) else {
            return Vec::new();
        };
        let prefix = format!("rel:{slug}:");
        child
            .streams()
            .into_iter()
            .map(|mut spec| {
                if !spec.key.starts_with(&prefix) {
                    spec.key = format!("{prefix}{}", spec.key);
                }
                spec
            })
            .collect()
    }

    /// 按 `rel:<slug>:` 前缀剥离并路由给对应已挂载子表；返回 `Ok(true)` 表示已按前缀接管。
    pub(crate) async fn on_stream(
        &mut self,
        item: StreamItem,
        ctx: &mut EventCtx<'_>,
    ) -> LiveResult<bool> {
        let Some(rest) = item.key().strip_prefix("rel:") else {
            return Ok(false);
        };
        let Some((slug, child_key)) = rest.split_once(':') else {
            return Ok(false);
        };
        let Some(idx) = self.tabs.iter().position(|tab| tab.slug == slug) else {
            ctx.skip_render();
            return Ok(true);
        };
        let Some(child) = self.mounted.get_mut(idx).and_then(Option::as_mut) else {
            ctx.skip_render();
            return Ok(true);
        };
        let child_key = child_key.to_owned();
        let (_, value) = item.into_parts();
        child
            .on_stream(StreamItem::new(child_key, value), ctx)
            .await?;
        if ctx.will_render_page()
            && let Some(owner) = self.owner.clone()
        {
            self.refresh_badges(&owner, ctx.viewer()).await;
        }
        Ok(true)
    }

    /// 将 topic 消息广播给当前激活的已挂载子表。
    pub(crate) async fn info(
        &mut self,
        message: &TopicMessage,
        ctx: &mut EventCtx<'_>,
    ) -> LiveResult {
        if let Some(child) = self.mounted.get_mut(self.active).and_then(Option::as_mut) {
            child.info(message, ctx).await?;
        } else {
            ctx.skip_render();
        }
        Ok(())
    }

    /// 透传当前激活子表的 `schema_state`。
    pub(crate) fn schema_state(&self) -> Value {
        self.mounted
            .get(self.active)
            .and_then(Option::as_ref)
            .map(ComponentBox::schema_state)
            .unwrap_or(Value::Null)
    }

    /// 刷新全部关联子表 Tab 的动态角标计数。
    pub(crate) async fn refresh_all_badges(&mut self, owner: &O, viewer: &Viewer) {
        if !self.tabs.is_empty() {
            self.refresh_badges(owner, viewer).await;
        }
    }

    pub(super) async fn refresh_badges(&mut self, owner: &O, viewer: &Viewer) {
        self.badges = futures_util::future::join_all(
            self.tabs.iter().map(|tab| tab.resolve_badge(owner, viewer)),
        )
        .await;
    }

    pub(super) async fn refresh_active_badge(&mut self, owner: &O, viewer: &Viewer) {
        if let Some(tab) = self
            .tabs
            .get(self.active)
            .filter(|tab| tab.badge_loader.is_some())
        {
            self.badges[self.active] = tab.resolve_badge(owner, viewer).await;
        }
    }
}
