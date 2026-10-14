//! 切断之后才返回的 handler：终态提交在被隔离的进程上发出，卡在断开的连接上；租约到期后另一进程接手重跑并结算。
//! 判据：至少有一个这样的 Task，它们的终态都来自接管方（另一个 pid、更大的 attempt），隔离进程那次返回不算数，
//! 恢复之后隔离进程上不再有它们的活动。

use super::super::events::{Event, Kind};
use super::super::handler::Settled;

pub struct Late<'a> {
    pub isolated_pid: u32,
    pub cut_applied_micros: u64,
    pub healed_micros: u64,
    pub ids: &'a [String],
    pub events: &'a [(u32, Vec<Event>)],
    pub outcomes: &'a [Settled],
}

/// 返回切断期间在隔离进程上返回、终态由接管方写下的 Task 数。
pub fn check(late: &Late<'_>) -> Result<usize, String> {
    let isolated = late
        .events
        .iter()
        .find(|(pid, _)| *pid == late.isolated_pid)
        .map(|(_, events)| events.as_slice())
        .ok_or("isolated instance returned no handler events")?;
    let mut finished_late = 0;
    for id in late.ids {
        let settled = late
            .outcomes
            .iter()
            .find(|settled| &settled.task == id)
            .ok_or_else(|| format!("Task {id} has no settled outcome"))?;
        super::settled_start(late.events, settled)?;
        let own: Vec<&Event> = isolated.iter().filter(|event| &event.task == id).collect();
        if let Some(event) = own
            .iter()
            .find(|event| event.at_micros >= late.healed_micros)
        {
            return Err(format!(
                "Task {id}: isolated handler still ran after the datasource healed: {event:?}"
            ));
        }
        let Some(returned) = own.iter().find(|event| {
            event.kind == Kind::Returned && event.at_micros >= late.cut_applied_micros
        }) else {
            continue;
        };
        if settled.pid == late.isolated_pid || settled.attempt <= returned.attempt {
            return Err(format!(
                "Task {id}: the finish the isolated instance sent during the cut won over the takeover: settled by pid {} attempt {}",
                settled.pid, settled.attempt
            ));
        }
        finished_late += 1;
    }
    if finished_late == 0 {
        return Err("no handler on the isolated instance returned during the cut; the late finish never happened".into());
    }
    Ok(finished_late)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(task: &str, attempt: u32, kind: Kind, at_micros: u64) -> Event {
        Event {
            task: task.to_owned(),
            attempt,
            kind,
            at_micros,
        }
    }

    fn settled(task: &str, pid: u32, attempt: u32) -> Settled {
        Settled {
            task: task.to_owned(),
            sequence: 0,
            pid,
            attempt,
        }
    }

    fn evidence(winner: Settled) -> Result<usize, String> {
        let ids = ["a".to_owned()];
        let events = [
            (
                2,
                vec![
                    event("a", 1, Kind::Started, 10),
                    event("a", 1, Kind::Returned, 30),
                ],
            ),
            (
                1,
                vec![
                    event("a", 2, Kind::Started, 50),
                    event("a", 2, Kind::Returned, 60),
                ],
            ),
        ];
        check(&Late {
            isolated_pid: 2,
            cut_applied_micros: 20,
            healed_micros: 100,
            ids: &ids,
            events: &events,
            outcomes: &[winner],
        })
    }

    #[test]
    fn a_finish_sent_during_the_cut_must_lose_to_the_takeover() {
        assert_eq!(evidence(settled("a", 1, 2)), Ok(1));
        let won = evidence(settled("a", 2, 1)).unwrap_err();
        assert!(won.contains("won over the takeover"), "{won}");
    }
}
