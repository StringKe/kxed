use super::ListPage;
use crate::fly::i18n::msg_with;
use crate::fly::resource::actions::PageHeader;
use crate::fly::resource::{PageSlots, ResourceContract, ResourceOperation, ResourcePage};
use crate::sdui::actions::Link;
use crate::sdui::{Closure, Color, MessageArg, Variant};

impl<R: ResourceContract> ListPage<R> {
    /// 嵌入式列表的页头操作并进表格工具条。槽位覆写了页头、动作区或整块正文时留在页头，覆写才作用得到默认动作。
    pub(super) fn header_in_toolbar(&self, slots: Option<&PageSlots>) -> bool {
        self.embedded_namespace.is_some() && slots.is_none_or(PageSlots::keeps_default_actions)
    }

    pub(super) fn chrome(&self, header_in_toolbar: bool) -> ResourcePage {
        let mut page = self.page.clone();
        if self.embedded_namespace.is_some() {
            page = page.embedded();
        }
        if self.error.is_some() {
            return page;
        }
        page = self.header_widgets.apply_page_copy(page);
        if header_in_toolbar {
            return page;
        }
        self.actions.page(page, None, self.page_header())
    }

    pub(super) fn page_header(&self) -> PageHeader<'_> {
        let mut header = PageHeader {
            toggle: self.trash_toggle(),
            table: Some(&self.table),
            ..PageHeader::default()
        };
        let creates = self.create_link
            && self.resource.supports_create()
            && self.access.allows(ResourceOperation::Create);
        if creates && !self.trash {
            header.primary = Some(
                Link::make(self.create_label(), self.create_url())
                    .variant(Variant::Filled)
                    .color(Color::Primary)
                    .skeleton(self.routes.skeletons().create.clone()),
            );
        }
        header
    }

    fn create_url(&self) -> String {
        super::embedded::child_url(
            &self.routes,
            self.routes.create(),
            &self.list_url(),
            self.embedded_namespace.as_deref(),
        )
    }

    fn create_label(&self) -> Closure<String> {
        msg_with(
            "fly-create-heading",
            vec![(
                "resource",
                MessageArg::from(R::localized_label(&self.language)),
            )],
        )
    }
}
