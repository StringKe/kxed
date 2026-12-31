use super::ListPage;
use crate::fly::resource::actions::ActionState;
use crate::fly::resource::{
    ACTION_DELETE, ACTION_DISMISS_FEEDBACK, ResourceContract, with_relation_query,
    with_view_tab_query,
};
use crate::sdui::EventCtx;

impl<R: ResourceContract> ListPage<R> {
    /// 绑定嵌入式关联子表的命名空间（通常为 relation slug），隔离删除事件与动作命名空间并保留 `?relation=<slug>` 回跳上下文。
    pub fn with_embedded_namespace(mut self, slug: impl Into<String>) -> Self {
        let slug = slug.into();
        self.embedded_namespace = (!slug.is_empty()).then_some(slug);
        if let Some(ns) = &self.embedded_namespace {
            let actions = std::mem::replace(&mut self.actions, ActionState::for_list(Vec::new()));
            self.actions = actions.with_namespace(ns);
        }
        self
    }

    /// 绑定到 `view_content` 主题页签下的嵌入式子表：按 `relation_slug` 隔离表键、动作与删除命名空间，并保留 `?tab=<tab_slug>` 上下文。
    pub(crate) fn with_embedded_view_tab(
        mut self,
        relation_slug: impl Into<String>,
        tab_slug: impl Into<String>,
    ) -> Self {
        let relation_slug = relation_slug.into();
        let tab_slug = tab_slug.into();
        self = self.with_embedded_namespace(relation_slug.clone());
        if !relation_slug.is_empty() {
            self.table.set_table_key(relation_slug);
        }
        self.embedded_view_tab = (!tab_slug.is_empty()).then_some(tab_slug);
        self
    }

    #[cfg(test)]
    pub(crate) fn embedded_namespace(&self) -> Option<&str> {
        self.embedded_namespace.as_deref()
    }

    pub(crate) fn delete_action_name(&self) -> String {
        match &self.embedded_namespace {
            Some(slug) => format!("fly_delete:{slug}"),
            None => ACTION_DELETE.to_string(),
        }
    }

    pub(crate) fn dismiss_feedback_action(&self) -> String {
        match &self.embedded_namespace {
            Some(slug) => format!("fly_dismiss_feedback:{slug}"),
            None => ACTION_DISMISS_FEEDBACK.to_string(),
        }
    }

    /// 行内删除弹窗的 key，「更多」里那份另带 `MENU_DELETE_SUFFIX`。
    pub(crate) fn delete_confirm_key(&self, id: &str) -> String {
        format!("{}:{id}", self.delete_action_name())
    }

    pub(super) fn is_delete_target(&self, target: &str) -> bool {
        if self.embedded_namespace.is_some() {
            target == self.delete_action_name() || target == ACTION_DELETE
        } else {
            target == ACTION_DELETE
        }
    }

    pub(super) fn attach_embedded_relation(&self, url: String) -> String {
        if let Some(tab) = &self.embedded_view_tab {
            return append_view_tab(url, tab);
        }
        match &self.embedded_namespace {
            Some(slug) => append_relation(url, slug),
            None => url,
        }
    }

    pub(super) fn sync_list_url(&mut self, ctx: &mut EventCtx<'_>) {
        if self.table.has_missing_filter_ref() {
            return;
        }
        if self.embedded_namespace.is_some() {
            ctx.navigate(self.list_url());
        } else {
            self.table.sync_url_in_place(ctx);
        }
    }
}

pub(super) fn append_view_tab(url: String, tab: &str) -> String {
    if url.is_empty() {
        return url;
    }
    let (base, query) = match url.split_once('?') {
        Some((base, query)) => (base, Some(query)),
        None => (url.as_str(), None),
    };
    with_view_tab_query(base, query, tab).0
}

pub(super) fn append_relation(url: String, slug: &str) -> String {
    if url.is_empty() {
        return url;
    }
    let (base, query) = match url.split_once('?') {
        Some((base, query)) => (base, Some(query)),
        None => (url.as_str(), None),
    };
    with_relation_query(base, query, slug).0
}

pub(super) fn child_url(
    routes: &crate::fly::resource::ResourceRoutes,
    page: String,
    list: &str,
    embedded: Option<&str>,
) -> String {
    let url = routes.append_return_to(page, list);
    match embedded {
        Some(slug) => append_relation(url, slug),
        None => url,
    }
}

/// `top_level` 为真时上一级就是面板首页，文案写「返回首页」；关联列表与内嵌列表的上一级是父记录页。
pub(super) fn back_link(
    parent: Option<String>,
    account_url: Option<&str>,
    embedded: Option<&str>,
    top_level: bool,
) -> Option<crate::sdui::actions::Link> {
    use crate::fly::i18n::msg;
    use crate::sdui::{RouteSkeleton, actions::Link};
    match (parent, account_url) {
        (Some(parent), _) => {
            let url = match embedded {
                Some(slug) => append_relation(parent, slug),
                None => parent,
            };
            let label = if top_level {
                "fly-back-home"
            } else {
                "fly-back-up"
            };
            Some(Link::make(msg(label), url).skeleton(RouteSkeleton::List))
        }
        (None, Some(url)) => Some(Link::make(msg("fly-account-return"), url.to_owned()).external()),
        (None, None) => None,
    }
}
