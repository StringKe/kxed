use super::EditPage;
use crate::fly::i18n;
use crate::fly::resource::actions::PageHeader;
use crate::fly::resource::feedback::header_delete;
use crate::fly::resource::{ResourceContract, ResourceError, ResourceOperation, ResourcePage};
use crate::sdui::{MessageArg, PageLanguage};

impl<R: ResourceContract> EditPage<R> {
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
        let mut header = PageHeader {
            primary_taken: true,
            ..PageHeader::default()
        };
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
}
