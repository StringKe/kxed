use super::{day_bound, filter_many, filter_text};
use kxed_core::AppErr;
use kxed_livecell::Language;
use kxed_livecell::fly::ops::{
    AuditActorMatch, AuditLogFilter, AuditLogPresenter, audit_entity_candidates,
};
use kxed_runtime::procedure::ListInput;

/// 把表格查询翻成审计筛选。不选类型时按「实际操作」过滤，只隐藏高频的 `authz_decision`；`all` 不排除任何类型。
pub(super) fn build(
    input: &ListInput,
    presenter: Option<&AuditLogPresenter>,
    languages: &[Language],
) -> Result<AuditLogFilter, AppErr> {
    let (kind, exclude_kinds) = match filter_text(input, "kind").as_deref() {
        None | Some("operations") => (None, vec!["authz_decision".to_owned()]),
        Some("all") => (None, Vec::new()),
        Some(specific) => (Some(specific.to_owned()), Vec::new()),
    };
    Ok(AuditLogFilter {
        kind,
        exclude_kinds,
        entities: filter_text(input, "entity")
            .map(|text| audit_entity_candidates(&text, presenter, languages))
            .unwrap_or_default(),
        subject_id: filter_text(input, "subject_id"),
        actions: filter_many(input, "action"),
        search: input
            .search
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned),
        actors: filter_text(input, "actor_id")
            .map(|text| AuditActorMatch::candidates(&text))
            .unwrap_or_default(),
        request_id: filter_text(input, "request_id"),
        created_from: day_bound(input, "created_at_from", |range| range.start_iso())?,
        created_to: day_bound(input, "created_at_to", |range| range.end_iso())?,
    })
}
