//! 从详情进入的编辑页：地址上记着 `from=view`，取消与面包屑先回到这条记录的详情，详情再带着同一个 `return_to` 回列表。

use super::EditPage;
use crate::fly::resource::{ResourceContract, ResourceRoutes};
use crate::sdui::RouteSkeleton;

const FROM_VIEW: &str = "from=view";

impl<R: ResourceContract> EditPage<R> {
    /// 取消回到进入本页的地方：从详情来回详情，其余回列表。
    pub(super) fn cancel_url(&self) -> String {
        self.view.clone().unwrap_or_else(|| self.list.clone())
    }

    /// 取消目标的占位形状：详情与列表版式不同，导航往返时占位要与到达的页面同形。
    pub(super) fn cancel_skeleton(&self) -> RouteSkeleton {
        let pages = self.routes.skeletons();
        match self.view {
            Some(_) => pages.record(false),
            None => pages.list.clone(),
        }
    }

    /// 动作成功后重新进入本页，来源与列表地址一并保留。
    pub(super) fn edit_url(&self, id: &str) -> String {
        match self.view {
            Some(_) => edit_from_view(&self.routes, id, &self.list),
            None => self
                .routes
                .append_return_to(self.routes.edit(id), &self.list),
        }
    }
}

/// 详情页的编辑入口：编辑地址记下来源，列表的 `return_to` 照常带上。
pub(crate) fn edit_from_view(routes: &ResourceRoutes, id: &str, list: &str) -> String {
    routes.append_return_to(format!("{}?{FROM_VIEW}", routes.edit(id)), list)
}

/// 从详情进入时，取消与面包屑要回到的详情地址；直接打开或从列表进入时没有这一段。
pub(crate) fn view_return(
    routes: &ResourceRoutes,
    id: &str,
    query: Option<&str>,
) -> Option<String> {
    let from_view = query.is_some_and(|query| {
        query
            .trim_start_matches('?')
            .split('&')
            .any(|pair| pair == FROM_VIEW)
    });
    from_view.then(|| routes.append_return_to(routes.view(id), &routes.return_to(query)))
}
