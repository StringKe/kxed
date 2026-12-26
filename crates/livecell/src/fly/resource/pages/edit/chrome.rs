use super::super::form::{self, FormView};
use super::{EditPage, submit};
use crate::fly::i18n;
use crate::fly::parts::form::PendingSaveConfirm;
use crate::fly::resource::actions::PageHeader;
use crate::fly::resource::feedback::header_delete;
use crate::fly::resource::{
    ACTION_SAVE, ResourceContract, ResourceError, ResourceOperation, ResourcePage,
};
use crate::sdui::{Button, Color, Link, MessageArg, PageLanguage, RenderCtx, RenderSsr};

impl<R: ResourceContract> EditPage<R> {
    /// 逐块覆写编辑页槽位（`header`/`actions`/`summary`/`content`/`sidebar`/`footer`），自动保留表单校验、乐观锁与刷新。
    pub fn slots<F>(mut self, f: F) -> Self
    where
        F: Fn(&crate::fly::resource::PageSlotCtx<'_>) -> crate::fly::resource::PageSlots
            + Send
            + Sync
            + 'static,
    {
        self.actions
            .merge_actions(crate::fly::resource::page_slots::probe_slot_actions(&f));
        self.slots = Some(std::sync::Arc::new(f));
        self
    }

    pub(super) fn render_ready(&self, ctx: RenderCtx<'_>, sink: &mut crate::RenderSink<'_>) {
        self.version.remember(&ctx, R::version_field());
        let slots = crate::fly::resource::page_slots::resolve_page_slots(
            ctx,
            Some(&self.record),
            self.access,
            |slot_ctx| self.resource.edit_slots(slot_ctx),
            self.slots.as_ref(),
        );
        let form = || self.render_form(ctx);
        let body = crate::sdui::Lazy::new(|s| {
            crate::store::rendered::upload_page(
                Some(self.routes.key().to_owned()),
                self.id.as_ref().map(ToString::to_string),
            );
            crate::fly::resource::render_secret_reveal(&ctx, self.revealed_secret.as_ref(), s);
            self.feedback.render(&ctx, s);
            slots.render_content(
                &ctx,
                |cs| {
                    crate::fly::resource::hook_bridge::wrap_edit_body(&ctx, &self.record, form, cs)
                },
                s,
            );
        });
        let chrome = slots.apply_to_page(self.chrome());
        sink.render(chrome.render(ctx, body));
    }

    pub(super) fn edit_heading(&self, record: impl Into<MessageArg>) -> String {
        let args = [("record", record.into())];
        i18n::text(&self.language, "fly-edit-heading", &args)
    }

    /// 记录取回前的标题拼资源名，取回后拼记录名：两者在中文里的空格规则不同，各用一条文案。
    pub(super) fn default_heading(page: &impl PageLanguage) -> String {
        let resource = R::localized_label(page).into();
        i18n::text(page, "fly-edit-title", &[("resource", resource)])
    }

    pub(super) fn chrome(&self) -> ResourcePage {
        let mut page = self.page.clone();
        // 没有记录时页头保留 mount 设好的「编辑 + 资源名」，状态标题只出现在结果页。
        let language = &self.language;
        if self.error.as_ref().is_some_and(ResourceError::is_not_found) {
            return page.heading(i18n::text(language, "fly-record-not-found", &[]));
        }
        if self.auto_heading && !self.record.is_null() {
            page = page.heading(self.edit_heading(R::record_label(&self.record, language)));
        }
        if self.error.is_some() {
            return page;
        }
        let mut header = PageHeader::default();
        if self.deletable
            && self.resource.supports_delete()
            && self.id.is_some()
            && self.access.allows(ResourceOperation::Delete)
        {
            let recoverable = self.access.allows(ResourceOperation::Restore);
            header.delete = Some(header_delete(R::localized_label(language), recoverable));
        }
        let id = self.id.as_ref().map(ToString::to_string);
        self.actions
            .page(page, id.as_deref().map(|id| (id, &self.record)), header)
    }

    pub(super) fn render_form<'a>(&'a self, ctx: RenderCtx<'a>) -> impl RenderSsr + 'a {
        let submit = if self.refresh_pending {
            Button::make(i18n::text(&ctx, "fly-reload-record", &[]))
                .action(submit::ACTION_RELOAD)
                .color(Color::Primary)
        } else {
            Button::make(i18n::label(&ctx, &self.submit_label))
                .action(ACTION_SAVE)
                .color(Color::Primary)
        };
        form::render_with_validation(
            ctx,
            FormView {
                schema: self
                    .resource
                    .form_for(crate::fly::resource::FormScope::Edit),
                key: Some(self.version.form_key()),
                submit,
                cancel: Link::make(i18n::label(&ctx, &self.cancel_label), self.cancel_url())
                    .skeleton(self.cancel_skeleton()),
                error: self.form_error.as_deref(),
                pending_confirm: self
                    .pending_confirm
                    .as_ref()
                    .map(PendingSaveConfirm::confirm),
                unsaved: !self.refresh_pending && (self.form.is_dirty() || self.version.restored()),
                local_choices: !self.form.has_wildcard_watcher(),
                submit_any_step: true,
            },
            !self.refresh_pending,
        )
    }
}
