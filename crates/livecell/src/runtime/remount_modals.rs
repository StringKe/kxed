use super::dispatch::{update_event, write_fields};
use super::{LivecellRuntime, PageState};
use crate::{EventCtx, Viewer};

impl LivecellRuntime {
    /// 重挂后仍开着的弹窗补发一次打开事件：异步选项这类打开时才取的数据只存在旧页面的 store 里。
    /// 只收组件写回的字段值；通知、跳转等其余产出丢弃，重挂不重复一次性副作用。
    pub(super) async fn reopen_modals(
        &self,
        updates: &[crate::ComponentUpdate],
        page: &mut PageState,
        viewer: &Viewer,
        locale: crate::Locale,
    ) {
        let language = self.inner.language(locale);
        for update in updates {
            if !update.path.starts_with("field:$ui:modal:")
                || !(update.value == true || update.value == "true")
            {
                continue;
            }
            let mut ctx = EventCtx::new(viewer)
                .with_language(language.clone())
                .with_runner(self.procedure_runner());
            ctx.set_fields(Some((page.field_store.clone(), page.collections.clone())));
            let event = update_event(&update.path, update.value.clone());
            let outcome = crate::live::within(
                self.procedure_runner(),
                viewer,
                page.component.event(event, &mut ctx),
            )
            .await;
            ctx.set_fields(None);
            let writes = ctx.take_field_writes();
            let limit = self.inner.config.max_field_store_bytes;
            let failed = match outcome {
                Ok(()) => write_fields(page, writes, &[], limit)
                    .err()
                    .map(|limit| format!("{limit:?}")),
                Err(error) => Some(error.to_string()),
            };
            if let Some(error) = failed {
                tracing::warn!(
                    target: "kxed::livecell",
                    path = %update.path,
                    error,
                    "remount could not reload an open modal"
                );
            }
        }
    }
}
