//! 死信页的 procedure：按失败时间分页列出、单条与批量重放、清除。权限在 `operator`，数据面是 facade 放进 AppState 的 `QueueAdmin`。

use super::operator::{app_err, require_operator};
use kxed_core::{AppCtx, AppErr, Collection, PageLinks, PageMeta};
use kxed_livecell::fly::ops::{DeadLetter, QueueAdmin};
use kxed_livecell::sdui::widgets::iso_utc;
use kxed_runtime::procedure::{mutation, query, ListInput, SortDirection, SortKey};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::sync::Arc;

const REPLAY: &str = "replay";
const PURGE: &str = "purge";
const REPLAY_SELECTED: &str = "replay_selected";
const PURGE_SELECTED: &str = "purge_selected";
const REPLAY_EVENT: &str = "dead_letter.replay";
const SORTED_CURSOR_PREFIX: &str = "idx:";
const MAX_SORTED_DEAD_LETTERS: usize = 2_000;
const PAGE_SCAN_BATCH: usize = 100;

#[derive(Serialize, Deserialize, kxed_core::garde::Validate, kxed_core::utoipa::ToSchema)]
pub(super) struct Target {
    #[garde(skip)]
    id: Option<String>,
}

#[derive(Serialize, Deserialize, kxed_core::garde::Validate, kxed_core::utoipa::ToSchema)]
pub(super) struct DeadLetterAction {
    #[garde(skip)]
    action: String,
    #[garde(skip)]
    id: Option<String>,
    #[garde(skip)]
    ids: Option<Vec<String>>,
}

#[derive(Serialize, Deserialize, kxed_core::utoipa::ToSchema)]
pub(super) struct DeadLetterView {
    pub(super) id: String,
    pub(super) name: String,
    failed_at: String,
    failure_code: Option<String>,
    failure: Option<String>,
}

/// 只放行列表；死信没有详情页，清除是带确认的动作，不走内置删除。
#[query(name = "ops.dead_letters.access")]
pub(super) async fn access(ctx: &AppCtx, input: Target) -> Result<Vec<String>, AppErr> {
    match super::operator::allows(ctx).await? {
        true if input.id.is_none() => Ok(vec!["list".to_owned()]),
        _ => Ok(Vec::new()),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DeadLetterSortCol {
    FailedAt,
    Name,
}

fn parse_sort(keys: &[SortKey]) -> Result<Vec<(DeadLetterSortCol, SortDirection)>, AppErr> {
    if keys.is_empty() {
        return Ok(vec![(
            DeadLetterSortCol::FailedAt,
            SortDirection::Descending,
        )]);
    }
    let mut parsed = Vec::with_capacity(keys.len());
    for key in keys {
        let col = match key.column.as_str() {
            "failed_at" => DeadLetterSortCol::FailedAt,
            "name" => DeadLetterSortCol::Name,
            other => {
                return Err(AppErr::unprocessable(format!(
                    "dead letters cannot be sorted by `{other}`"
                )));
            }
        };
        parsed.push((col, key.direction));
    }
    Ok(parsed)
}

fn parse_offset_cursor(raw: Option<&str>) -> Result<usize, AppErr> {
    let Some(raw) = raw else {
        return Ok(0);
    };
    let Some(num) = raw.strip_prefix(SORTED_CURSOR_PREFIX) else {
        return Err(AppErr::unprocessable("the dead letter cursor is invalid"));
    };
    num.parse::<usize>()
        .map_err(|_| AppErr::unprocessable("the dead letter cursor is invalid"))
}

fn sort_dead_letters(letters: &mut [DeadLetter], sorts: &[(DeadLetterSortCol, SortDirection)]) {
    let tie_dir = sorts
        .first()
        .map_or(SortDirection::Descending, |(_, dir)| *dir);
    letters.sort_by(|a, b| {
        for &(col, dir) in sorts {
            let ord = match col {
                DeadLetterSortCol::FailedAt => a.failed_at.cmp(&b.failed_at),
                DeadLetterSortCol::Name => a.name.cmp(&b.name),
            };
            let ord = if dir == SortDirection::Descending {
                ord.reverse()
            } else {
                ord
            };
            if ord != Ordering::Equal {
                return ord;
            }
        }
        let tie = a.id.cmp(&b.id);
        if tie_dir == SortDirection::Descending {
            tie.reverse()
        } else {
            tie
        }
    });
}

#[query(name = "ops.dead_letters.list")]
pub(super) async fn list(
    ctx: &AppCtx,
    input: ListInput,
) -> Result<Collection<DeadLetterView>, AppErr> {
    require_operator(ctx).await?;
    let limit = input.per_page_within(100) as usize;
    let sorts = parse_sort(&input.sort)?;
    let admin = admin(ctx)?;
    let native_asc = sorts.as_slice() == [(DeadLetterSortCol::FailedAt, SortDirection::Ascending)]
        && input
            .after
            .as_deref()
            .is_none_or(|cursor| !cursor.starts_with(SORTED_CURSOR_PREFIX));
    if native_asc {
        let page = admin
            .dead_letters(input.after.as_deref(), limit)
            .await
            .map_err(app_err)?;
        let has_more = page.next.is_some();
        return Ok(Collection {
            data: page.letters.iter().map(view).collect(),
            meta: PageMeta::Cursor {
                limit: limit as u64,
                next_cursor: page.next,
                has_more,
            },
            links: PageLinks::default(),
        });
    }
    let offset = parse_offset_cursor(input.after.as_deref())?;
    let mut collected = Vec::new();
    let mut cursor: Option<String> = None;
    while collected.len() < MAX_SORTED_DEAD_LETTERS {
        let batch = (MAX_SORTED_DEAD_LETTERS - collected.len()).min(PAGE_SCAN_BATCH);
        let page = admin
            .dead_letters(cursor.as_deref(), batch)
            .await
            .map_err(app_err)?;
        collected.extend(page.letters);
        match page.next {
            Some(next) if collected.len() < MAX_SORTED_DEAD_LETTERS => cursor = Some(next),
            _ => break,
        }
    }
    sort_dead_letters(&mut collected, &sorts);
    let end = (offset + limit).min(collected.len());
    let has_more = end < collected.len();
    let slice = if offset < collected.len() {
        &collected[offset..end]
    } else {
        &[]
    };
    Ok(Collection {
        data: slice.iter().map(view).collect(),
        meta: PageMeta::Cursor {
            limit: limit as u64,
            next_cursor: has_more.then(|| format!("{SORTED_CURSOR_PREFIX}{end}")),
            has_more,
        },
        links: PageLinks::default(),
    })
}

/// 死信没有详情页，`access` 不放行查看，页面不会按 id 取一条。
#[query(name = "ops.dead_letters.find")]
pub(super) async fn find(ctx: &AppCtx, _input: Target) -> Result<DeadLetterView, AppErr> {
    require_operator(ctx).await?;
    Err(AppErr::not_found())
}

/// 写入前重读调用者的角色。单条的目标已不是死信时是找不到；批量里已被处理的跳过。
#[mutation(name = "ops.dead_letters.action")]
pub(super) async fn act(ctx: &AppCtx, input: DeadLetterAction) -> Result<(), AppErr> {
    require_operator(ctx).await?;
    let admin = admin(ctx)?;
    let ids = match (input.action.as_str(), input.id, input.ids) {
        (REPLAY | PURGE, Some(id), _) => vec![id],
        (REPLAY_SELECTED | PURGE_SELECTED, _, Some(ids)) => ids,
        _ => return Err(AppErr::forbidden()),
    };
    if ids.is_empty() {
        return Err(AppErr::unprocessable(
            "the action needs at least one dead letter",
        ));
    }
    let targets: Vec<&str> = ids.iter().map(String::as_str).collect();
    match input.action.as_str() {
        REPLAY => {
            admin.replay(&ids[0]).await.map_err(app_err)?;
            log_write(REPLAY_EVENT, &targets);
            Ok(())
        }
        REPLAY_SELECTED => replay_all(&*admin, &ids).await,
        _ => {
            let purged = admin.purge(&ids).await.map_err(app_err)?;
            if purged == 0 && input.action == PURGE {
                return Err(AppErr::not_found());
            }
            log_write("dead_letter.purge", &targets);
            Ok(())
        }
    }
}

/// 逐条重放：已被别人重放或清除的跳过；遇到其他失败就停下，已重放的不会回到死信里，重试时它们按已处理跳过。
/// 停下之前已重放的部分照样记日志，失败的这次批量也查得到写了哪些。
async fn replay_all(admin: &dyn QueueAdmin, ids: &[String]) -> Result<(), AppErr> {
    let mut replayed: Vec<&str> = Vec::with_capacity(ids.len());
    let mut failure = None;
    for id in ids {
        match admin.replay(id).await {
            Ok(_) => replayed.push(id),
            Err(error) if error.kind() == kxed_livecell::fly::ResourceErrorKind::NotFound => {}
            Err(error) => {
                failure = Some(error);
                break;
            }
        }
    }
    if !replayed.is_empty() {
        log_write(REPLAY_EVENT, &replayed);
    }
    match failure {
        Some(error) => Err(app_err(error)),
        None => Ok(()),
    }
}

fn admin(ctx: &AppCtx) -> Result<Arc<dyn QueueAdmin>, AppErr> {
    let state = ctx
        .state::<Arc<dyn QueueAdmin>>()
        .ok_or_else(|| AppErr::internal("the queue admin is not registered"))?;
    Ok((*state).clone())
}

fn view(letter: &DeadLetter) -> DeadLetterView {
    DeadLetterView {
        id: letter.id.clone(),
        name: letter.name.clone(),
        failed_at: iso_utc(letter.failed_at),
        failure_code: letter.failure_code.clone(),
        failure: letter.failure.clone(),
    }
}

fn log_write(action: &'static str, targets: &[&str]) {
    tracing::info!(
        target: "kxed::livecell",
        action,
        targets = targets.join(","),
        "Fly ops page write"
    );
}
