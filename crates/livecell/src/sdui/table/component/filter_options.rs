//! 下拉筛选器的选项取数：挂载与筛选范围变化时并发加载，远程下拉另外响应输入与「加载更多」。
//! 结果写进页面的 `$async_filter_options` 缓存，渲染只读缓存。

use super::Table;
use crate::fly::ResourceError;
use crate::sdui::fields::remote_options::{
    self, MORE, RemoteOptionsLoader, RemoteOptionsQuery, SEEN, selected_values,
};
use crate::sdui::fields::select::first_page::remember_labels;
use crate::sdui::schema::ClosureCtx;
use crate::sdui::table::TableQuery;
use crate::sdui::table::filter::{AsyncFilterOptionsLoader, FilterOptionsSource};
use crate::sdui::{ComponentEvent, ComponentOperation, PageLanguage, RenderOperation, Viewer};
use crate::store::get_path;
use futures_util::future::try_join_all;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

const PAGE: &str = ":options_page";

/// 筛选取数共用的输入：操作者、当前查询与页面语言。
pub(crate) struct FilterOptionsCtx<'a, L> {
    pub(crate) viewer: &'a Viewer,
    pub(crate) query: &'a TableQuery,
    pub(crate) language: &'a L,
}

/// 下拉筛选器搜索框与「加载更多」的事件；先看它再构造表格定义。
pub(crate) fn is_filter_options_event(event: &ComponentEvent) -> bool {
    matches!(event.operation, ComponentOperation::Update { .. })
        && event.target.starts_with("field:$table.")
        && (event.target.ends_with(":search") || event.target.ends_with(":page"))
}

impl Table {
    /// 加载各筛选器的选项并写进 `cache`。`typed` 是事件期的 field store：只重取依赖当前查询的筛选器，远程下拉沿用搜索框里的词。
    pub(crate) async fn load_async_filter_options<L: PageLanguage>(
        &self,
        input: FilterOptionsCtx<'_, L>,
        typed: Option<&Value>,
        cache: &mut Map<String, Value>,
    ) -> Result<(), ResourceError> {
        let (errors, state) = (BTreeMap::new(), Value::Null);
        let ctx = ClosureCtx::for_render(
            &errors,
            &state,
            input.viewer,
            RenderOperation::Direct,
            false,
        )
        .with_language(input.language.locale(), input.language.catalog());
        let pages = self
            .filter_options_loaders()
            .into_iter()
            .filter(|(_, loader)| typed.is_none() || loader.depends_on_query())
            .map(|(key, loader)| {
                let (input, ctx) = (&input, &ctx);
                async move {
                    let page = match &loader.source {
                        FilterOptionsSource::All(load) => {
                            let items = load(input.viewer, input.query).await?;
                            let items = items.iter().map(|option| {
                                json!({ "value": option.value(), "label": option.label_text(ctx) })
                            });
                            (items.collect::<Vec<_>>(), None)
                        }
                        FilterOptionsSource::Remote(load) => {
                            let search = self.typed_search(&key, typed);
                            let query = self.remote_query(&key, search, 1, input);
                            match remote_page(load, query, ctx).await {
                                Ok((items, more)) => (items, Some(more)),
                                // 远程筛选的第一页只是预取：取不到不挡列表，用户搜索时照常报错。
                                Err(error) => {
                                    tracing::warn!(target: "kxed::livecell", filter = %key, %error, "remote filter options first page failed");
                                    return Ok(None);
                                }
                            }
                        }
                    };
                    Ok::<_, ResourceError>(Some((key, page)))
                }
            });
        for (key, (items, more)) in try_join_all(pages).await?.into_iter().flatten() {
            if let Some(more) = more {
                let selected = self.selected_filter_values(&key);
                remember_labels(cache, format!("{key}{SEEN}"), &items, |value| {
                    selected.iter().any(|item| item == value)
                });
                cache.insert(format!("{key}{MORE}"), Value::Bool(more));
                cache.insert(format!("{key}{PAGE}"), json!(1));
            }
            cache.insert(key, Value::Array(items));
        }
        Ok(())
    }

    /// 认领远程下拉筛选器的搜索与翻页：只更新 `cache` 里的选项，不改查询。不是本表的远程筛选时返回 `false`。
    pub(crate) async fn search_filter_options<L: PageLanguage>(
        &self,
        event: &ComponentEvent,
        input: FilterOptionsCtx<'_, L>,
        store: &Value,
        cache: &mut Map<String, Value>,
    ) -> Result<bool, ResourceError> {
        let ComponentOperation::Update { value } = &event.operation else {
            return Ok(false);
        };
        let Some((path, control)) = event
            .target
            .strip_prefix("field:")
            .and_then(|target| target.rsplit_once(':'))
        else {
            return Ok(false);
        };
        let Some((key, load)) =
            self.filter_options_loaders()
                .into_iter()
                .find_map(|(key, loader)| match loader.source {
                    FilterOptionsSource::Remote(load) if self.is_filter_path(&key, path) => {
                        Some((key, load))
                    }
                    _ => None,
                })
        else {
            return Ok(false);
        };
        let page_key = format!("{key}{PAGE}");
        let (search, page) = if control == "search" {
            (value.as_str().unwrap_or_default().to_owned(), 1)
        } else {
            let shown = cache.get(&page_key).and_then(Value::as_u64).unwrap_or(0);
            (search_text(store, path).unwrap_or_default(), shown + 1)
        };
        let errors = BTreeMap::new();
        let ctx =
            ClosureCtx::for_render(&errors, store, input.viewer, RenderOperation::Event, false)
                .with_language(input.language.locale(), input.language.catalog());
        let query = self.remote_query(&key, search, page, &input);
        let (items, more) = remote_page(&load, query, &ctx).await?;
        // 勾选可能还没提交，提交前见过的名称都留着，重新加载时才清掉没选中的。
        remember_labels(cache, format!("{key}{SEEN}"), &items, |_| true);
        cache.insert(format!("{key}{MORE}"), Value::Bool(more));
        cache.insert(page_key, json!(page));
        match cache.get_mut(&key) {
            Some(Value::Array(shown)) if page > 1 => shown.extend(items),
            _ => {
                cache.insert(key, Value::Array(items));
            }
        }
        Ok(true)
    }

    /// 同一个键在筛选栏与高级搜索里都声明时只取一次，先声明的为准。
    fn filter_options_loaders(&self) -> BTreeMap<String, AsyncFilterOptionsLoader> {
        let mut loaders = BTreeMap::new();
        let advanced = self
            .toolbar
            .advanced_search
            .iter()
            .flat_map(|search| search.all_filters())
            .flat_map(|filter| filter.async_options_loaders());
        for (key, loader) in self
            .toolbar
            .filters
            .iter()
            .flat_map(|filter| filter.async_options_loaders())
            .chain(advanced)
        {
            loaders.entry(key).or_insert(loader);
        }
        loaders
    }

    fn is_filter_path(&self, key: &str, path: &str) -> bool {
        path == self.state.filter_path(key) || path == self.state.draft_path(key)
    }

    fn typed_search(&self, key: &str, store: Option<&Value>) -> String {
        store
            .and_then(|store| {
                search_text(store, &self.state.draft_path(key))
                    .or_else(|| search_text(store, &self.state.filter_path(key)))
            })
            .unwrap_or_default()
    }

    fn remote_query<L>(
        &self,
        key: &str,
        search: String,
        page: u64,
        input: &FilterOptionsCtx<'_, L>,
    ) -> RemoteOptionsQuery {
        RemoteOptionsQuery {
            viewer: input.viewer.clone(),
            search,
            page,
            selected: self.selected_filter_values(key),
            field: key.to_owned(),
            row_scope: None,
            form_state: json!(input.query.filters()),
        }
    }

    /// 已生效的取值加上抽屉里还没应用的草稿，两处的标签都要显示名称。
    fn selected_filter_values(&self, key: &str) -> Vec<String> {
        let applied = self.state.query().filter(key);
        let mut values: Vec<String> = Vec::new();
        for value in applied
            .into_iter()
            .chain(self.state.filter_draft(key))
            .flat_map(selected_values)
        {
            if !values.contains(&value) {
                values.push(value);
            }
        }
        values
    }
}

fn search_text(store: &Value, path: &str) -> Option<String> {
    get_path(store, &format!("{path}:search"))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

async fn remote_page(
    load: &RemoteOptionsLoader,
    query: RemoteOptionsQuery,
    ctx: &ClosureCtx<'_>,
) -> Result<(Vec<Value>, bool), ResourceError> {
    let page = load(query).await?;
    let items = remote_options::serialize_remote_options(&page.options, ctx);
    Ok((items, page.has_more))
}
