//! `FlyTable` 的标题与空态文案。

use super::FlyTable;
use crate::sdui::Text;

impl FlyTable {
    /// 表格标题带上的标题，前面带表格图标，也是表格的可访问名称，与 `ListPage::table_heading` 相同。不写或传空串不显示标题。
    #[must_use]
    pub fn heading(mut self, heading: impl Into<Text>) -> Self {
        self.heading = Some(heading.into());
        self
    }

    #[must_use]
    pub fn empty_heading(mut self, heading: impl Into<Text>) -> Self {
        self.empty_heading = Some(heading.into());
        self
    }

    #[must_use]
    pub fn empty_description(mut self, description: impl Into<Text>) -> Self {
        self.empty_description = Some(description.into());
        self
    }
}
