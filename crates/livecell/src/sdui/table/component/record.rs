//! 整行点击行为的构造项：地址、wire 动作与目标页占位形状。

use super::Table;
use crate::sdui::RouteSkeleton;
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure};
use crate::sdui::table::column::{Column, TableColumn};
use serde_json::Value;

impl Table {
    /// 整行点击跳转到这个地址。求值根是整条记录，地址走与列 `url` 相同的 scheme 白名单。
    /// 自带 `url` 的列与可编辑列不受影响。链接写在主列上；没有一列能承载它，或主列自带 `url` 时，调试构建渲染有地址的行会 panic。
    pub fn record_url(mut self, url: impl IntoClosure<String>) -> Self {
        self.rows.record_url = Some(url.into_closure());
        self
    }

    /// 以 `url` 作整行地址、`skeleton` 作它的占位形状；某一行给空串时，该行用此前声明的 `record_url` 与它的占位形状。
    pub(crate) fn record_url_over(
        mut self,
        url: impl IntoClosure<String>,
        skeleton: RouteSkeleton,
    ) -> Self {
        let declared = self.rows.record_url.take();
        let declared_by = self.rows.record_skeleton_by.take();
        let declared_shape = self.rows.record_skeleton.take();
        let url = url.into_closure();
        let probe = url.clone();
        self.rows.record_skeleton_by = Some(Closure::new(move |ctx: &ClosureCtx<'_>| {
            if !probe.get(ctx).is_empty() {
                return Some(skeleton.clone());
            }
            match &declared_by {
                Some(by) => by.get(ctx),
                None => declared_shape.clone(),
            }
        }));
        self.record_url(move |ctx: &ClosureCtx<'_>| {
            let own = url.get(ctx);
            match &declared {
                Some(declared) if own.is_empty() => declared.get(ctx),
                _ => own,
            }
        })
    }

    /// 承载整行链接的主列：先取标了 `record_title` 的列，没有就取第一列。窄屏收起的列与关了 `record_link` 的列（可编辑列、动作列、快捷筛选列）承载不了，跳过。
    pub(crate) fn main_column(&self) -> Option<&Column> {
        let usable = || {
            self.columns
                .iter()
                .map(|column| column.column())
                .filter(|column| !column.narrow_hidden && column.record_link)
        };
        usable()
            .find(|column| column.record_title)
            .or_else(|| usable().next())
    }

    /// 点整行进入目标页时内容区的加载占位形状，不声明用通用页面形状。
    pub fn record_skeleton(mut self, skeleton: RouteSkeleton) -> Self {
        self.rows.record_skeleton = Some(skeleton);
        self
    }

    /// 按行决定目标页的占位形状，求值根是整条记录；同一张表里有的行进编辑页、有的行只能看详情时用它，优先于 `record_skeleton`。
    pub fn record_skeleton_by(
        mut self,
        skeleton: impl Fn(&ClosureCtx<'_>) -> RouteSkeleton + Send + Sync + 'static,
    ) -> Self {
        self.rows.record_skeleton_by = Some(Closure::new(move |ctx: &ClosureCtx<'_>| {
            Some(skeleton(ctx))
        }));
        self
    }

    pub fn record_url_in_new_tab(mut self) -> Self {
        self.rows.record_url_new_tab = true;
        self
    }

    /// 整行点击触发一次 wire 动作。`record_url` 存在时优先走地址，因为能写成地址的行为要保持可分享、可回退。
    pub fn record_action(mut self, action: impl IntoClosure<String>) -> Self {
        self.rows.record_action = Some(action.into_closure());
        self
    }

    /// 整行动作的参数，默认是这一行的 key。求值根是整条记录。
    pub fn record_arguments(mut self, arguments: impl IntoClosure<Vec<Value>>) -> Self {
        self.rows.record_arguments = Some(arguments.into_closure());
        self
    }
}
