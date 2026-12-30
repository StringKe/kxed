//! 按输入词远程搜索的下拉筛选器。取数闭包与表单下拉的 `Select::remote_options` 同一种，结果按页缓存在 `$async_filter_options`。

use super::{ASYNC_FILTER_OPTIONS_KEY, AsyncFilterOptionsLoader, SelectFilter};
use crate::sdui::FieldHookError;
use crate::sdui::fields::SelectOption;
use crate::sdui::fields::remote_options::{
    self, MORE, RemoteOptionsPage, RemoteOptionsQuery, SEEN, selected_values,
};
use crate::sdui::fields::select::remote::RemotePage;
use crate::sdui::table::filter::PreparedFilter;
use serde_json::Value;

impl SelectFilter {
    /// 输入时向服务端要匹配项，下拉里只有当前这一页；签名与 `Select::remote_options` 相同，同一个取数函数可以两处共用。
    /// 页面打开与筛选范围变化时取第一页，`query.selected` 是当前已选值，`query.form_state` 是各筛选键的当前取值；
    /// `search` 为空时应把已选值一并返回，从网址带入的值才能显示名称。
    #[cfg_attr(docsrs, doc(cfg(feature = "fly")))]
    pub fn remote_options<F, Fut, E>(mut self, loader: F) -> Self
    where
        F: Fn(RemoteOptionsQuery) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Result<RemoteOptionsPage, E>> + Send + 'static,
        E: Into<FieldHookError>,
    {
        let loader = remote_options::loader(loader);
        self.async_options = Some(AsyncFilterOptionsLoader::remote(loader));
        self.searchable = true;
        self
    }

    fn is_remote(&self) -> bool {
        self.async_options
            .as_ref()
            .is_some_and(AsyncFilterOptionsLoader::is_remote)
    }

    /// 已选但不在 `listed` 里的值与名称，没有见过名称的用原值；不是远程搜索时一律为空，过期的取值照旧不显示。
    pub(super) fn unlisted(
        &self,
        filter: &PreparedFilter<'_>,
        listed: &[(String, String)],
    ) -> Vec<(String, String)> {
        let Some(value) = filter.value(&self.key).filter(|_| self.is_remote()) else {
            return Vec::new();
        };
        let seen: Vec<(String, String)> =
            remote_options::labelled(self.cached(SEEN, filter)).collect();
        selected_values(value)
            .into_iter()
            .filter(|value| !value.is_empty() && !listed.iter().any(|(known, _)| known == value))
            .map(|value| {
                let label = seen
                    .iter()
                    .find(|(known, _)| *known == value)
                    .map_or_else(|| value.clone(), |(_, label)| label.clone());
                (value, label)
            })
            .collect()
    }

    pub(super) fn remote_page(
        &self,
        filter: &PreparedFilter<'_>,
        listed: &[(String, String)],
    ) -> Option<RemotePage> {
        self.is_remote().then(|| RemotePage {
            has_more: self.cached(MORE, filter).and_then(Value::as_bool) == Some(true),
            unlisted: self
                .unlisted(filter, listed)
                .into_iter()
                .map(|(value, label)| SelectOption::new(value, label))
                .collect(),
        })
    }

    fn cached<'a>(&self, suffix: &str, filter: &PreparedFilter<'a>) -> Option<&'a Value> {
        filter
            .ctx()
            .get(ASYNC_FILTER_OPTIONS_KEY)?
            .get(format!("{}{suffix}", self.key))
    }
}
