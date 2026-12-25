//! 判据只读控制管道交回的事件、共享存储里的终态与外部账本，不读框架内部状态。

use super::events::{Event, Kind};
use super::handler::Settled;
use super::ledger::Row;
use std::collections::BTreeMap;

pub struct Evidence<'a> {
    pub isolated_pid: u32,
    pub cut_requested_micros: u64,
    pub cut_applied_micros: u64,
    pub healed_micros: u64,
    pub ids: &'a [String],
    pub events: &'a [(u32, Vec<Event>)],
    pub outcomes: &'a [Settled],
    pub rows: &'a [Row],
}

#[derive(Debug, PartialEq, Eq)]
pub struct Summary {
    pub stranded: usize,
    /// 每个被接管任务的新 handler 开始时刻减前任 handler 撤销时刻，取最小值。
    pub min_handover_gap_micros: u64,
    /// 切断生效到前任 handler 被撤销的最长间隔，上限是一个租期。
    pub max_revoke_after_cut_micros: u64,
}

pub fn check(evidence: &Evidence<'_>) -> Result<Summary, String> {
    let outcomes = single_outcomes(evidence)?;
    let ledger = single_rows(evidence, &outcomes)?;
    for settled in outcomes.values() {
        settled_start(evidence.events, settled)?;
    }
    let isolated = evidence
        .events
        .iter()
        .find(|(pid, _)| *pid == evidence.isolated_pid)
        .map(|(_, events)| events.as_slice())
        .ok_or("isolated instance returned no handler events")?;
    let mut summary = Summary {
        stranded: 0,
        min_handover_gap_micros: u64::MAX,
        max_revoke_after_cut_micros: 0,
    };
    for id in evidence.ids {
        let own: Vec<&Event> = isolated.iter().filter(|event| &event.task == id).collect();
        let started = own.iter().any(|event| {
            event.kind == Kind::Started && event.at_micros < evidence.cut_applied_micros
        });
        let finished_before_cut = own.iter().any(|event| {
            event.kind == Kind::Returned && event.at_micros < evidence.cut_requested_micros
        });
        if let Some(late) = own
            .iter()
            .find(|event| event.at_micros >= evidence.healed_micros)
        {
            return Err(format!(
                "Task {id}: isolated handler still ran after the datasource healed: {late:?}"
            ));
        }
        if !started || finished_before_cut {
            continue;
        }
        if let Some(effect) = own.iter().find(|event| {
            matches!(
                event.kind,
                Kind::SideEffect | Kind::Committed | Kind::Returned
            ) && event.at_micros >= evidence.cut_requested_micros
        }) {
            return Err(format!(
                "Task {id}: isolated handler reached its side effect after losing the datasource: {effect:?}"
            ));
        }
        let revoked = own
            .iter()
            .filter(|event| event.kind == Kind::Revoked)
            .map(|event| event.at_micros)
            .max()
            .ok_or_else(|| format!("Task {id}: isolated handler was never revoked"))?;
        let takeover = evidence
            .events
            .iter()
            .filter(|(pid, _)| *pid != evidence.isolated_pid)
            .flat_map(|(_, events)| events)
            .filter(|event| &event.task == id && event.kind == Kind::Started)
            .map(|event| event.at_micros)
            .min()
            .ok_or_else(|| format!("Task {id}: no other instance took over"))?;
        if takeover <= revoked {
            return Err(format!(
                "Task {id}: takeover started {}us before the isolated handler was revoked",
                revoked - takeover
            ));
        }
        if outcomes[id.as_str()].pid == evidence.isolated_pid {
            return Err(format!(
                "Task {id}: the isolated instance settled a Task it lost"
            ));
        }
        if ledger[id.as_str()].written_at_micros <= revoked {
            return Err(format!(
                "Task {id}: the committed side effect predates the revocation of the isolated handler"
            ));
        }
        summary.stranded += 1;
        summary.min_handover_gap_micros = summary.min_handover_gap_micros.min(takeover - revoked);
        summary.max_revoke_after_cut_micros = summary
            .max_revoke_after_cut_micros
            .max(revoked.saturating_sub(evidence.cut_applied_micros));
    }
    if summary.stranded == 0 {
        return Err(
            "the isolated instance held no running ledger Task when the datasource was cut".into(),
        );
    }
    Ok(summary)
}

fn single_outcomes<'a>(
    evidence: &'a Evidence<'_>,
) -> Result<BTreeMap<&'a str, &'a Settled>, String> {
    let mut outcomes = BTreeMap::new();
    for settled in evidence.outcomes {
        if outcomes.insert(settled.task.as_str(), settled).is_some() {
            return Err(format!("Task {} settled twice", settled.task));
        }
    }
    for id in evidence.ids {
        if !outcomes.contains_key(id.as_str()) {
            return Err(format!("Task {id} has no settled outcome"));
        }
    }
    if outcomes.len() != evidence.ids.len() {
        return Err("settled outcomes include Tasks that were not submitted".into());
    }
    Ok(outcomes)
}

/// 每个 TaskId 恰好一行账本，并且写下它的就是终态被接受的那次执行。
fn single_rows<'a>(
    evidence: &'a Evidence<'_>,
    outcomes: &BTreeMap<&str, &Settled>,
) -> Result<BTreeMap<&'a str, &'a Row>, String> {
    let mut rows: BTreeMap<&str, Vec<&Row>> = BTreeMap::new();
    for row in evidence.rows {
        rows.entry(row.task.as_str()).or_default().push(row);
    }
    let mut single = BTreeMap::new();
    for (task, written) in rows {
        let settled = outcomes
            .get(task)
            .ok_or_else(|| format!("ledger row for unknown Task {task}"))?;
        match written.as_slice() {
            [row] if row.pid == settled.pid && row.attempt == settled.attempt => {
                single.insert(task, *row);
            }
            [row] => {
                return Err(format!(
                    "Task {task}: ledger written by pid {} attempt {}, result settled by pid {} attempt {}",
                    row.pid, row.attempt, settled.pid, settled.attempt
                ));
            }
            rows => {
                return Err(format!(
                    "Task {task}: {} committed side effects: {rows:?}",
                    rows.len()
                ));
            }
        }
    }
    if single.len() != evidence.ids.len() {
        return Err(format!(
            "{} of {} Tasks have a ledger row",
            single.len(),
            evidence.ids.len()
        ));
    }
    Ok(single)
}

/// 终态里的 pid 与 attempt 必须对应结算进程上一次真实开始的 handler。
fn settled_start(events: &[(u32, Vec<Event>)], settled: &Settled) -> Result<(), String> {
    let started = events
        .iter()
        .filter(|(pid, _)| *pid == settled.pid)
        .flat_map(|(_, events)| events)
        .any(|event| {
            event.task == settled.task
                && event.attempt == settled.attempt
                && event.kind == Kind::Started
        });
    if started {
        Ok(())
    } else {
        Err(format!(
            "Task {}: settled by pid {} attempt {} without a matching handler start",
            settled.task, settled.pid, settled.attempt
        ))
    }
}

pub mod late;
#[cfg(test)]
mod tests;
