//! 详情页页头里随记录变化的两处：标题旁的状态徽标、标题下的副标题。

use super::ResourcePage;
use crate::sdui::Badge;
use crate::sdui::schema::{Schema, SchemaNode};

/// [`ResourceContract::record_heading`](super::ResourceContract::record_heading) 的返回值；两处都留空时页头只有记录名。
#[derive(Default)]
pub struct RecordHeading {
    pub(crate) status: Option<Badge>,
    pub(crate) subheading: Option<String>,
}

impl RecordHeading {
    pub fn new() -> Self {
        Self::default()
    }

    /// 标题右侧的状态徽标，例如账户的「正常」「已停用」。
    pub fn status(mut self, badge: Badge) -> Self {
        self.status = Some(badge);
        self
    }

    /// 标题下方的一行纯文字，例如账户的显示名；空串当作没有。
    pub fn subheading(mut self, text: impl Into<String>) -> Self {
        self.subheading = Some(text.into()).filter(|text| !text.is_empty());
        self
    }

    /// 写进详情页页头：徽标排在标题复制键之前，同占标题右侧一格；页面已声明静态副标题时不覆盖。
    pub(crate) fn apply(self, mut page: ResourcePage, copy: Option<SchemaNode>) -> ResourcePage {
        if let (Some(text), None) = (self.subheading, page.current_subheading()) {
            page = page.subheading(text);
        }
        match (self.status, copy) {
            (Some(badge), Some(copy)) => {
                page.status(Schema::new().component(badge).component(copy))
            }
            (Some(badge), None) => page.status(badge),
            (None, Some(copy)) => page.status(copy),
            (None, None) => page,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sdui::{Color, RenderCtx, RenderSsr};

    fn header(page: ResourcePage) -> String {
        let mut buf = crate::HtmlBuffer::new();
        let mut assets = crate::AssetCollector::new();
        let mut sink = crate::RenderSink::new(&mut buf, &mut assets);
        page.render(RenderCtx::new("p", 0), "").render_to(&mut sink);
        crate::fly::strip_kx_anchors(&buf.into_string())
    }

    #[test]
    fn status_badge_precedes_the_copy_button_and_subheading_yields_to_a_static_one() {
        let heading = || {
            RecordHeading::new()
                .status(Badge::make("已停用").color(Color::Danger))
                .subheading("小明")
        };
        let copy = SchemaNode::raw_html("<button data-copy></button>");
        let html = header(heading().apply(ResourcePage::make("xiaoming"), Some(copy)));
        let status = &html[html.find("kxed-resource-page-status").expect("status slot")..];
        assert!(status.find("已停用") < status.find("data-copy"), "{html}");
        assert!(html.contains(">小明</p>"), "{html}");

        let fixed = ResourcePage::make("xiaoming").subheading("固定说明");
        let html = header(heading().apply(fixed, None));
        assert!(
            html.contains(">固定说明</p>") && !html.contains("小明"),
            "{html}"
        );
        let html = header(
            RecordHeading::new()
                .subheading("")
                .apply(ResourcePage::make("x"), None),
        );
        assert!(
            !html.contains("kxed-resource-page-status") && !html.contains("<p"),
            "{html}"
        );
    }
}
