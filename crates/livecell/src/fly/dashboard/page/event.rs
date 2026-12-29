//! `DashboardPage` 的用户事件：筛选、刷新、单卡重试，以及忙时延后刷新的补刷。

use super::super::fetch::retry_index;
use super::super::filters::{self, ACTION_FILTER_APPLY, ACTION_FILTER_RESET};
use super::{ACTION_REFRESH, ACTION_RETRY, DashboardContract, DashboardPage};
use crate::fly::refresh::is_user_interacting;
use crate::sdui::{ComponentEvent, EventCtx, LiveError, LiveResult};

impl<D: DashboardContract> DashboardPage<D> {
    pub(super) async fn handle_event(
        &mut self,
        event: ComponentEvent,
        ctx: &mut EventCtx<'_>,
    ) -> LiveResult {
        let viewer = ctx.viewer().clone();
        if let Some(next_filters) = filters::apply_event(&event, ctx, &self.filters) {
            self.filters = next_filters;
            // 非 live 字段随动作批次逐个回写，跟着取数会让点一次「筛选」取 N+1 轮。
            if event.target != ACTION_FILTER_APPLY && !self.filter_bar.is_live(&event.target) {
                return Ok(());
            }
            self.note_full_reload();
            self.load(&viewer, self.all(), true).await;
            return Ok(());
        }
        let (picked, refresh_context) = match event.target.as_str() {
            ACTION_REFRESH => {
                self.note_full_reload();
                (self.all(), true)
            }
            ACTION_FILTER_RESET => {
                self.filters = self.default_filters.clone();
                self.note_full_reload();
                (self.all(), true)
            }
            ACTION_RETRY => {
                let index = retry_index(&event)
                    .filter(|index| *index < self.slots.len())
                    .ok_or_else(|| LiveError::invalid("dashboard retry names no widget"))?;
                (vec![index], false)
            }
            // 弹窗与抽屉开合本身不取数，只给延后的刷新一个补刷时机。
            target if target.starts_with("field:$ui:") || target.starts_with("field:$drawer.") => {
                (Vec::new(), false)
            }
            target => return Err(LiveError::not_found(format!("unknown event {target}"))),
        };
        if refresh_context || !picked.is_empty() {
            self.load(&viewer, picked, refresh_context).await;
        }
        if self
            .refresh
            .take_deferred(is_user_interacting(ctx, false, false))
        {
            self.load(&viewer, self.all(), true).await;
        }
        Ok(())
    }

    /// 整页重取覆盖了延后的那次刷新。
    fn note_full_reload(&mut self) {
        self.refresh.reset_polls();
        let _ = self.refresh.take_deferred(false);
    }
}
