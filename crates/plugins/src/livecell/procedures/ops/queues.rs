//! 队列页的 procedure：列表、详情与暂停恢复。权限在 `operator`，数据面是 facade 放进 AppState 的 `QueueAdmin`。

use super::operator::{app_err, require_operator};
use crate::livecell::ctx::AppCtxLivecell;
use kxed_core::{AppCtx, AppErr, Collection, PageLinks, PageMeta};
use kxed_livecell::fly::ops::{QueueAdmin, QueueStatus};
use kxed_livecell::sdui::widgets::iso_utc;
use kxed_runtime::procedure::{mutation, query, ListInput, SortDirection, SortKey};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::sync::Arc;

const PAUSE: &str = "pause";
const RESUME: &str = "resume";

#[derive(Serialize, Deserialize, kxed_core::garde::Validate, kxed_core::utoipa::ToSchema)]
pub(super) struct Target {
    #[garde(skip)]
    id: Option<String>,
}

#[derive(Serialize, Deserialize, kxed_core::garde::Validate, kxed_core::utoipa::ToSchema)]
pub(super) struct QueueAction {
    #[garde(skip)]
    action: String,
    #[garde(skip)]
    id: Option<String>,
}

#[derive(Serialize, Deserialize, kxed_core::utoipa::ToSchema)]
pub(super) struct QueueView {
    id: String,
    pub(super) name: String,
    paused: bool,
    paused_until: Option<String>,
    #[schema(maximum = 9_007_199_254_740_991_u64)]
    scheduled: u64,
    #[schema(maximum = 9_007_199_254_740_991_u64)]
    queued: u64,
    #[schema(maximum = 9_007_199_254_740_991_u64)]
    running: u64,
    #[schema(maximum = 9_007_199_254_740_991_u64)]
    waiting: u64,
    #[schema(maximum = 9_007_199_254_740_991_u64)]
    unfinished: u64,
}

/// 只放行列表；队列没有详情页，暂停与恢复走带确认的动作，不进 `access` 的写入项。
#[query(name = "ops.queues.access")]
pub(super) async fn access(ctx: &AppCtx, input: Target) -> Result<Vec<String>, AppErr> {
    match super::operator::allows(ctx).await? {
        true if input.id.is_none() => Ok(vec!["list".to_owned()]),
        _ => Ok(Vec::new()),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum QueueSortCol {
    Name,
    Paused,
    Scheduled,
    Queued,
    Running,
    Waiting,
    Unfinished,
}

fn parse_sort(keys: &[SortKey]) -> Result<Vec<(QueueSortCol, SortDirection)>, AppErr> {
    if keys.is_empty() {
        return Ok(vec![(QueueSortCol::Name, SortDirection::Ascending)]);
    }
    let mut parsed = Vec::with_capacity(keys.len());
    for key in keys {
        let col = match key.column.as_str() {
            "name" => QueueSortCol::Name,
            "paused" => QueueSortCol::Paused,
            "scheduled" => QueueSortCol::Scheduled,
            "queued" => QueueSortCol::Queued,
            "running" => QueueSortCol::Running,
            "waiting" => QueueSortCol::Waiting,
            "unfinished" => QueueSortCol::Unfinished,
            other => {
                return Err(AppErr::unprocessable(format!(
                    "queues cannot be sorted by `{other}`"
                )));
            }
        };
        parsed.push((col, key.direction));
    }
    Ok(parsed)
}

fn sort_queues(queues: &mut [QueueStatus], sorts: &[(QueueSortCol, SortDirection)]) {
    let tie_dir = sorts
        .first()
        .map_or(SortDirection::Ascending, |(_, dir)| *dir);
    queues.sort_by(|a, b| {
        for &(col, dir) in sorts {
            let ord = match col {
                QueueSortCol::Name => a.name.cmp(&b.name),
                QueueSortCol::Paused => a.paused.cmp(&b.paused),
                QueueSortCol::Scheduled => a.scheduled.cmp(&b.scheduled),
                QueueSortCol::Queued => a.queued.cmp(&b.queued),
                QueueSortCol::Running => a.running.cmp(&b.running),
                QueueSortCol::Waiting => a.waiting.cmp(&b.waiting),
                QueueSortCol::Unfinished => a.unfinished().cmp(&b.unfinished()),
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
        let tie = a.name.cmp(&b.name);
        if tie_dir == SortDirection::Descending {
            tie.reverse()
        } else {
            tie
        }
    });
}

/// 队列只有十几个，一页列完并按请求排序键做确定性排序。
#[query(name = "ops.queues.list")]
pub(super) async fn list(ctx: &AppCtx, input: ListInput) -> Result<Collection<QueueView>, AppErr> {
    require_operator(ctx).await?;
    let sorts = parse_sort(&input.sort)?;
    let mut queues = admin(ctx)?.queues().await.map_err(app_err)?;
    sort_queues(&mut queues, &sorts);
    let limit = queues.len() as u64;
    Ok(Collection {
        data: queues.iter().map(view).collect(),
        meta: PageMeta::Cursor {
            limit,
            next_cursor: None,
            has_more: false,
        },
        links: PageLinks::default(),
    })
}

#[query(name = "ops.queues.find")]
pub(super) async fn find(ctx: &AppCtx, input: Target) -> Result<QueueView, AppErr> {
    require_operator(ctx).await?;
    let id = input
        .id
        .ok_or_else(|| AppErr::unprocessable("the queue procedure needs an id"))?;
    let queues = admin(ctx)?.queues().await.map_err(app_err)?;
    queues
        .iter()
        .find(|queue| queue.name == id)
        .map(view)
        .ok_or_else(AppErr::not_found)
}

/// 写入前重读调用者的角色；暂停与恢复都可以重复执行，不再核对队列此刻的状态。
#[mutation(name = "ops.queues.action")]
pub(super) async fn act(ctx: &AppCtx, input: QueueAction) -> Result<(), AppErr> {
    require_operator(ctx).await?;
    let id = input
        .id
        .ok_or_else(|| AppErr::unprocessable("the queue procedure needs an id"))?;
    let admin = admin(ctx)?;
    let applied = match input.action.as_str() {
        PAUSE => admin.pause(&id).await.map(|()| "queue.pause"),
        RESUME => admin.resume(&id).await.map(|()| "queue.resume"),
        _ => return Err(AppErr::not_found()),
    };
    let event = applied.map_err(app_err)?;
    log_write(ctx, event, &id)?;
    Ok(())
}

fn admin(ctx: &AppCtx) -> Result<Arc<dyn QueueAdmin>, AppErr> {
    let state = ctx
        .state::<Arc<dyn QueueAdmin>>()
        .ok_or_else(|| AppErr::internal("the queue admin is not registered"))?;
    Ok((*state).clone())
}

fn view(queue: &QueueStatus) -> QueueView {
    QueueView {
        id: queue.name.clone(),
        name: queue.name.clone(),
        paused: queue.paused,
        paused_until: queue.paused_until.map(iso_utc),
        scheduled: queue.scheduled,
        queued: queue.queued,
        running: queue.running,
        waiting: queue.waiting,
        unfinished: queue.unfinished(),
    }
}

/// 每次写入成功后记一条，谁在什么时候暂停了哪个队列，日志里查得到。
fn log_write(ctx: &AppCtx, action: &'static str, target: &str) -> Result<(), AppErr> {
    let viewer = ctx.viewer()?;
    tracing::info!(
        target: "kxed::livecell",
        action,
        guard = viewer.guard(),
        subject = viewer.subject(),
        targets = target,
        "Fly ops page write"
    );
    Ok(())
}
