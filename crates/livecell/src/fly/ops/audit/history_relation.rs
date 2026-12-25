//! 单条记录「修改记录」通用子表组件：按 `(entities, subject_id)` 过滤 `AuditLogSource`，自动排除 `authz_decision`，供资源 `embedded_relations()` 一行挂出。

use super::AuditLogResource;
use super::history_format::{format_record, resolve_actor_names};
use super::labels::{action_colors, action_display, actor_display};
use super::view::append_extra_column;
use crate::fly::i18n::msg;
use crate::fly::ops::{
    AuditLogExtraColumn, AuditLogFilter, AuditLogPresenter, AuditLogRecord, AuditLogSort,
    AuditLogSortColumn, AuditLogSource,
};
use crate::fly::resource::{
    EmbeddedRelation, ListPage, RecordTarget, ResourceAccess, ResourceContract, ResourceError,
    ResourceErrorKind, ResourceOperation, ResourceReply,
};
use crate::sdui::{
    BadgeColumn, ClosureCtx, ComponentFuture, DateColumn, Infolist, PageLanguage, Record,
    RecordPage, Schema, Table, TableQuery, TableSort, TableState, TextColumn, Viewer, cell_text,
};
use serde_json::Value;
use std::fmt::Display;
use std::future::Future;
use std::sync::Arc;

/// 可选的自定义鉴权回调，用于覆盖默认放行（由父记录 `ViewPage` 把关）的行为。
pub type AuditHistoryAuthorizer =
    Arc<dyn Fn(&Viewer) -> ComponentFuture<'static, Result<bool, ResourceError>> + Send + Sync>;

/// 单条记录的只读「修改记录」资源，作为详情页内嵌关联子表展示。
#[derive(Clone)]
pub struct RecordAuditHistoryResource {
    source: Arc<dyn AuditLogSource>,
    entities: Vec<String>,
    subject_id: String,
    presenter: Option<AuditLogPresenter>,
    authorizer: Option<AuditHistoryAuthorizer>,
}

impl RecordAuditHistoryResource {
    pub fn new(
        source: Arc<dyn AuditLogSource>,
        entities: impl IntoIterator<Item = impl Into<String>>,
        subject_id: impl Into<String>,
    ) -> Self {
        Self {
            source,
            entities: entities.into_iter().map(Into::into).collect(),
            subject_id: subject_id.into(),
            presenter: None,
            authorizer: None,
        }
    }

    /// 绑定 [`AuditLogPresenter`] 以解析操作者名称、动作文案、变更字段名及扩展列。
    #[must_use]
    pub fn with_presenter(mut self, presenter: AuditLogPresenter) -> Self {
        self.presenter = Some(presenter);
        self
    }

    /// 绑定自定义鉴权回调；未设置时默认放行 `List`/`View`（由父记录 `ViewPage` 把关权限）。
    #[must_use]
    pub fn with_authorizer<F, Fut>(mut self, authorizer: F) -> Self
    where
        F: Fn(&Viewer) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<bool, ResourceError>> + Send + 'static,
    {
        self.authorizer = Some(Arc::new(move |viewer| Box::pin(authorizer(viewer))));
        self
    }

    fn base_filter(&self) -> AuditLogFilter {
        AuditLogFilter {
            entities: self.entities.clone(),
            subject_id: Some(self.subject_id.clone()),
            exclude_kinds: vec!["authz_decision".to_owned()],
            ..AuditLogFilter::default()
        }
    }
}

/// 便捷构造器：在父资源的 `embedded_relations()` 中一行挂出「修改记录」Tab。
pub fn audit_history_relation<O>(
    source: Arc<dyn AuditLogSource>,
    entities: impl IntoIterator<Item = impl Into<String>>,
    presenter: Option<AuditLogPresenter>,
) -> EmbeddedRelation<O>
where
    O: Display + Clone + Send + Sync + 'static,
{
    let entities: Vec<String> = entities.into_iter().map(Into::into).collect();
    EmbeddedRelation::configured("audit-history", "修改记录", move |owner: O| {
        let mut resource =
            RecordAuditHistoryResource::new(source.clone(), entities.clone(), owner.to_string());
        if let Some(presenter) = presenter.clone() {
            resource = resource.with_presenter(presenter);
        }
        ListPage::make(resource).record_target(RecordTarget::None)
    })
}

impl ResourceContract for RecordAuditHistoryResource {
    type Record = Value;
    type Id = String;

    fn label() -> String {
        "Change history".to_owned()
    }

    fn plural_label() -> String {
        "Change history".to_owned()
    }

    fn localized_label(page: &impl PageLanguage) -> String {
        if page.locale().as_str().starts_with("zh") {
            "修改记录".to_owned()
        } else {
            Self::label()
        }
    }

    fn localized_plural_label(page: &impl PageLanguage) -> String {
        Self::localized_label(page)
    }

    fn form() -> Schema {
        Schema::new()
    }

    fn supports_create(&self) -> bool {
        false
    }

    fn supports_delete(&self) -> bool {
        false
    }

    fn access(
        &self,
        viewer: &Viewer,
        _id: Option<&Self::Id>,
    ) -> impl ResourceReply<ResourceAccess> {
        let authorizer = self.authorizer.clone();
        let viewer = viewer.clone();
        async move {
            let allowed = match authorizer {
                Some(check) => check(&viewer).await?,
                None => true,
            };
            Ok(if allowed {
                ResourceAccess::none()
                    .allow(ResourceOperation::List)
                    .allow(ResourceOperation::View)
            } else {
                ResourceAccess::none()
            })
        }
    }

    fn table(state: &TableState) -> Table {
        build_history_table(state, &[])
    }

    fn table_for(&self, state: &TableState) -> Table {
        let extras = self
            .presenter
            .as_ref()
            .map(AuditLogPresenter::extra_columns)
            .unwrap_or(&[]);
        build_history_table(state, extras)
    }

    fn table_defaults() -> TableQuery {
        TableQuery::new()
            .cursor_pagination()
            .with_sort(TableSort::descending("created_at"))
    }

    fn list(&self, _viewer: &Viewer, query: &TableQuery) -> impl ResourceReply<RecordPage> {
        let source = self.source.clone();
        let filter = self.base_filter();
        let presenter = self.presenter.clone();
        let sort = resolve_sort(query.sort());
        let cursor = query.cursor().map(str::to_owned);
        let limit = usize::try_from(query.per_page())
            .unwrap_or(20)
            .clamp(1, 100);
        async move {
            let mut entries = source
                .entries_sorted(&filter, Some(sort), cursor.as_deref(), limit + 1)
                .await?;
            let has_more = entries.len() > limit;
            if has_more {
                entries.truncate(limit);
            }
            let next_cursor = has_more.then(|| entries.last().map(entry_cursor)).flatten();
            let actor_names = resolve_actor_names(presenter.as_ref(), &entries).await;
            let records: Vec<Record> = entries
                .iter()
                .map(|entry| {
                    let value = format_record(entry, presenter.as_ref(), &actor_names);
                    Record::new(entry.id.to_string(), value)
                })
                .collect();
            Ok(RecordPage::new(records).with_cursors(None, next_cursor))
        }
    }

    fn find(&self, _viewer: &Viewer, id: &Self::Id) -> impl ResourceReply<Self::Record> {
        let source = self.source.clone();
        let entities = self.entities.clone();
        let subject_id = self.subject_id.clone();
        let presenter = self.presenter.clone();
        let raw_id = id.clone();
        async move {
            let parsed = raw_id
                .parse::<i64>()
                .map_err(|_| ResourceError::operation(ResourceErrorKind::NotFound))?;
            let Some(entry) = source.entry(parsed).await? else {
                return Err(ResourceError::operation(ResourceErrorKind::NotFound));
            };
            let entity_matches = entities.is_empty() || entities.contains(&entry.entity);
            if entry.subject_id != subject_id || !entity_matches {
                return Err(ResourceError::operation(ResourceErrorKind::NotFound));
            }
            let actor_names =
                resolve_actor_names(presenter.as_ref(), std::slice::from_ref(&entry)).await;
            Ok(format_record(&entry, presenter.as_ref(), &actor_names))
        }
    }

    fn infolist(record: &Value) -> Infolist {
        AuditLogResource::infolist(record)
    }

    fn detail(record: &Value) -> Schema {
        AuditLogResource::detail(record)
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }
}

fn build_history_table(state: &TableState, extra_columns: &[AuditLogExtraColumn]) -> Table {
    let created_at = DateColumn::make("created_at")
        .label(msg("fly-audit-log-created-at"))
        .viewer_time_zone()
        .sortable();
    let action = BadgeColumn::make("action")
        .label(msg("fly-audit-log-action"))
        .format_state_using(action_display)
        .colors(action_colors());
    let actor = TextColumn::make("actor_label")
        .label(msg("fly-audit-log-actor"))
        .format_state_using(actor_display)
        .tooltip(|ctx: &ClosureCtx<'_>| cell_text(ctx.get("actor")));
    let changes = TextColumn::make("changes_summary")
        .label(msg("fly-audit-log-changes"))
        .wrap();

    let mut table = Table::make(state)
        .refreshable()
        .column(created_at)
        .column(action)
        .column(actor)
        .column(changes);
    for extra in extra_columns {
        table = append_extra_column(table, extra);
    }
    table
}

fn resolve_sort(sort: Option<&TableSort>) -> AuditLogSort {
    match sort {
        Some(sort) if sort.column() == "id" => {
            AuditLogSort::new(AuditLogSortColumn::Id, sort.direction())
        }
        Some(sort) => AuditLogSort::new(AuditLogSortColumn::CreatedAt, sort.direction()),
        None => AuditLogSort::default(),
    }
}

fn entry_cursor(entry: &AuditLogRecord) -> String {
    format!("{}|{}", entry.created_at, entry.id)
}
