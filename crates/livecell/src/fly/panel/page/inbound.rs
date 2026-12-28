//! 推送到本页的消息与流元素：先给外壳部件，外壳不认领的交给内层页面。调用方负责套上面板默认值与查看者时区。

use super::{INNER_STREAM_PREFIX, PanelPage};
use crate::sdui::{EventCtx, LiveResult, StreamItem, TopicMessage};

impl PanelPage {
    pub(super) async fn route_info(
        &mut self,
        message: &TopicMessage,
        ctx: &mut EventCtx<'_>,
    ) -> LiveResult {
        if self.shell_info(message, ctx).await? {
            self.bump_shell_epoch();
            return Ok(());
        }
        match &mut self.inner {
            Some(inner) => inner.info(message, ctx).await,
            None => {
                ctx.skip_render();
                Ok(())
            }
        }
    }

    pub(super) async fn route_stream(
        &mut self,
        item: StreamItem,
        ctx: &mut EventCtx<'_>,
    ) -> LiveResult {
        if self.shell_stream(item.key(), ctx).await? {
            self.bump_shell_epoch();
            return Ok(());
        }
        if !self.allow_current_page(ctx.viewer()).await? {
            self.clear().await?;
            return Err(self.denied());
        }
        let item = match item.key().strip_prefix(INNER_STREAM_PREFIX) {
            Some(stripped) => {
                let key = stripped.to_owned();
                let (_, value) = item.into_parts();
                StreamItem::new(key, value)
            }
            None => item,
        };
        match &mut self.inner {
            Some(inner) => inner.on_stream(item, ctx).await,
            None => {
                ctx.skip_render();
                Ok(())
            }
        }
    }
}
