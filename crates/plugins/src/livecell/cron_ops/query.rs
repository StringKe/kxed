//! Cron 定时计划列表的拉取、搜索、多列稳定排序与双模式分页切片。
//! 计划总数通常在数十条以内，全量拉取后再排序分页可保证跨页顺序稳定且不破坏 `CronAdmin` 契约。

use super::{CronAdmin, CronScheduleView, row_to_value};
use kxed_livecell::fly::sdui::{Record, RecordPage, SortDirection, TableQuery};
use kxed_livecell::fly::{ResourceError, ResourceErrorKind};
use serde_json::Value;
use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::time::SystemTime;

const FETCH_PAGE_SIZE: usize = 256;
/// 全量收集上限，防止异常数据源返回过量记录或无限游标导致内存失控。
const MAX_COLLECTED_ROWS: usize = 10_000;
const MAX_FETCH_PAGES: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SortColumn {
    Name,
    Task,
    Paused,
    Declared,
    NextFireAt,
}

impl SortColumn {
    fn parse(column: &str) -> Option<Self> {
        match column {
            "name" => Some(Self::Name),
            "task" => Some(Self::Task),
            "paused" => Some(Self::Paused),
            "declared" => Some(Self::Declared),
            "next_fire_at" => Some(Self::NextFireAt),
            _ => None,
        }
    }
}

enum CursorBoundary {
    After(usize),
    Before(usize),
}

pub(super) async fn list_schedules(
    admin: &dyn CronAdmin,
    query: &TableQuery,
) -> Result<RecordPage, ResourceError> {
    let task = query
        .filters()
        .get("task")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let mut rows = collect_schedules(admin, task).await?;
    let search = query.search().trim().to_ascii_lowercase();
    if !search.is_empty() {
        rows.retain(|row| matches_search(row, &search));
    }
    let sorts = active_sorts(query);
    sort_rows(&mut rows, &sorts);
    paginate_rows(rows, query)
}

async fn collect_schedules(
    admin: &dyn CronAdmin,
    task: Option<&str>,
) -> Result<Vec<CronScheduleView>, ResourceError> {
    let mut rows = Vec::new();
    let mut after: Option<String> = None;
    let mut seen_cursors = BTreeSet::new();
    for _ in 0..MAX_FETCH_PAGES {
        let remaining = MAX_COLLECTED_ROWS.saturating_sub(rows.len());
        if remaining == 0 {
            break;
        }
        let limit = FETCH_PAGE_SIZE.min(remaining);
        let page = admin.schedules(task, after.as_deref(), limit).await?;
        rows.extend(page.rows.into_iter().take(remaining));
        match page.next {
            Some(cursor) if !cursor.is_empty() && seen_cursors.insert(cursor.clone()) => {
                after = Some(cursor);
            }
            _ => break,
        }
    }
    Ok(rows)
}

fn matches_search(row: &CronScheduleView, needle: &str) -> bool {
    row.name.to_ascii_lowercase().contains(needle)
        || row
            .label
            .as_deref()
            .is_some_and(|label| label.to_ascii_lowercase().contains(needle))
        || row
            .description
            .as_deref()
            .is_some_and(|desc| desc.to_ascii_lowercase().contains(needle))
        || row.task.to_ascii_lowercase().contains(needle)
        || row.expression.to_ascii_lowercase().contains(needle)
}

fn active_sorts(query: &TableQuery) -> Vec<(SortColumn, SortDirection)> {
    query
        .sorts()
        .iter()
        .filter(|sort| {
            query
                .capabilities()
                .is_none_or(|allowed| allowed.allows_sort(sort.column()))
        })
        .filter_map(|sort| SortColumn::parse(sort.column()).map(|col| (col, sort.direction())))
        .collect()
}

fn sort_rows(rows: &mut [CronScheduleView], specs: &[(SortColumn, SortDirection)]) {
    if specs.is_empty() || rows.len() <= 1 {
        return;
    }
    // 末尾按最后排序列同向追加 `name` 与 `id` tie-breaker，确保多页切片顺序严格一致。
    let tie_direction = specs
        .last()
        .map_or(SortDirection::Ascending, |(_, direction)| *direction);
    rows.sort_by(|left, right| compare_rows(left, right, specs, tie_direction));
}

fn compare_rows(
    left: &CronScheduleView,
    right: &CronScheduleView,
    specs: &[(SortColumn, SortDirection)],
    tie_direction: SortDirection,
) -> Ordering {
    for &(column, direction) in specs {
        let ord = compare_column(left, right, column, direction);
        if ord != Ordering::Equal {
            return ord;
        }
    }
    compare_column(left, right, SortColumn::Name, tie_direction)
        .then_with(|| apply_direction(left.id.cmp(&right.id), tie_direction))
}

fn compare_column(
    left: &CronScheduleView,
    right: &CronScheduleView,
    column: SortColumn,
    direction: SortDirection,
) -> Ordering {
    match column {
        SortColumn::Name => apply_direction(cmp_text(&left.name, &right.name), direction),
        SortColumn::Task => apply_direction(cmp_text(&left.task, &right.task), direction),
        SortColumn::Paused => apply_direction(left.paused.cmp(&right.paused), direction),
        SortColumn::Declared => apply_direction(left.declared.cmp(&right.declared), direction),
        SortColumn::NextFireAt => {
            cmp_next_fire_at(left.next_fire_at, right.next_fire_at, direction)
        }
    }
}

/// 未排期任务（`None`）无论升序还是降序都排在末尾，避免未调度项顶到列表最前。
fn cmp_next_fire_at(
    left: Option<SystemTime>,
    right: Option<SystemTime>,
    direction: SortDirection,
) -> Ordering {
    match (left, right) {
        (Some(l), Some(r)) => apply_direction(l.cmp(&r), direction),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn apply_direction(ord: Ordering, direction: SortDirection) -> Ordering {
    match direction {
        SortDirection::Ascending => ord,
        SortDirection::Descending => ord.reverse(),
    }
}

fn cmp_text(left: &str, right: &str) -> Ordering {
    let ord = if left.is_ascii() && right.is_ascii() {
        left.bytes()
            .map(|byte| byte.to_ascii_lowercase())
            .cmp(right.bytes().map(|byte| byte.to_ascii_lowercase()))
    } else {
        left.chars()
            .flat_map(char::to_lowercase)
            .cmp(right.chars().flat_map(char::to_lowercase))
    };
    ord.then_with(|| left.cmp(right))
}

fn paginate_rows(
    rows: Vec<CronScheduleView>,
    query: &TableQuery,
) -> Result<RecordPage, ResourceError> {
    let limit = usize::try_from(query.per_page().clamp(1, 256)).unwrap_or(25);
    if query.uses_cursor() {
        return paginate_cursor(rows, query.cursor(), limit);
    }
    let total = rows.len() as u64;
    let offset = usize::try_from(query.offset())
        .unwrap_or(usize::MAX)
        .min(rows.len());
    let end = offset.saturating_add(limit).min(rows.len());
    let has_more = end < rows.len();
    let records = rows[offset..end]
        .iter()
        .map(|row| Record::new(row.id.clone(), row_to_value(row)));
    let page = RecordPage::new(records).with_more(has_more);
    if query.is_simple_pagination() {
        Ok(page)
    } else {
        Ok(page.with_total(total))
    }
}

fn paginate_cursor(
    rows: Vec<CronScheduleView>,
    cursor: Option<&str>,
    limit: usize,
) -> Result<RecordPage, ResourceError> {
    let len = rows.len();
    let (start, end) = match cursor {
        None => (0, limit.min(len)),
        Some(token) => match parse_cursor(token)? {
            CursorBoundary::After(offset) => {
                let start = offset.min(len);
                (start, start.saturating_add(limit).min(len))
            }
            CursorBoundary::Before(offset) => {
                let end = offset.min(len);
                (end.saturating_sub(limit), end)
            }
        },
    };
    let previous = (start > 0).then(|| format!("before:{start}"));
    let next = (end < len).then(|| format!("after:{end}"));
    let records = rows[start..end]
        .iter()
        .map(|row| Record::new(row.id.clone(), row_to_value(row)));
    Ok(RecordPage::new(records).with_cursors(previous, next))
}

fn parse_cursor(token: &str) -> Result<CursorBoundary, ResourceError> {
    let invalid = || ResourceError::operation(ResourceErrorKind::Invalid);
    if let Some(rest) = token.strip_prefix("after:") {
        return rest
            .parse::<usize>()
            .map(CursorBoundary::After)
            .map_err(|_| invalid());
    }
    if let Some(rest) = token.strip_prefix("before:") {
        return rest
            .parse::<usize>()
            .map(CursorBoundary::Before)
            .map_err(|_| invalid());
    }
    Err(invalid())
}
