//! 待认领 format 2 计划记录的交错模型，状态机见 `crates/runtime/docs/TASK-STORAGE.md` 的「计划记录状态机」。
//! 两个进程各执行一段服务调用脚本，每次计划读写前停下，由调度方逐步放行并穷举全部可达交错。

mod gate;
mod process;
mod spec;

use crate::service_support::{Host, Probe, settings};
use gate::{Event, GateStore, Lane, run_as};
use kxed_core::audit::Actor;
use kxed_runtime::task::storage::{CronAdmission, StoredCronSchedule, TaskStore};
use kxed_runtime::task::{CronCancelOutcome, CronSchedule};
use process::{BACKLOG_MS, Performed, Process, SEVEN, view};
use spec::{Call, Cursor, Record, Seen, Sem, View};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

type Trace = Vec<(Vec<usize>, usize)>;

/// 7 field 规范化形式按内部编号星期编码，用于解析存储中的既有计划表达式；调用方手写的 7 field 数字星期由 `parse` 拒绝。
pub(crate) fn cron(expression: &str) -> CronSchedule {
    match expression.split_whitespace().count() {
        7 => CronSchedule::parse_normalized(expression),
        _ => CronSchedule::parse(expression),
    }
    .unwrap()
}

/// 认领、取消、重建与推进两两交错；调度方以扫描读到的代次和游标推进，与调度器的存储调用相同。
pub(crate) async fn check_legacy_claims(store: Arc<dyn TaskStore>) {
    use Call::{Advance, CancelUnclaimed, Read, Schedule};
    use Sem::{Five, Seven};
    let scenarios: [[&[Call]; 2]; 6] = [
        [&[Schedule(Seven)], &[Schedule(Seven)]],
        [&[Schedule(Seven)], &[Schedule(Five)]],
        [&[Schedule(Seven)], &[Read, Advance]],
        [&[Schedule(Five)], &[Read, Advance]],
        [&[Schedule(Seven)], &[CancelUnclaimed, CancelUnclaimed]],
        [&[Schedule(Five)], &[CancelUnclaimed, Schedule(Seven)]],
    ];
    let mut explorer = Explorer::new(store).await;
    for scripts in scenarios {
        let runs = explorer.explore(scripts).await;
        assert!(runs > 1, "{scripts:?} explored {runs} interleavings");
    }
    for host in explorer.hosts {
        host.service.shutdown().await.unwrap();
    }
}

struct Explorer {
    inner: Arc<dyn TaskStore>,
    gate: Arc<GateStore>,
    hosts: [Host; 2],
    plans: u32,
}

impl Explorer {
    /// 调度方停下的进程仍在服务端时限内计时，时限放宽到远超一次交错的耗时。
    async fn new(inner: Arc<dyn TaskStore>) -> Self {
        let gate = GateStore::new(inner.clone());
        let mut settings = settings();
        settings.scheduling_enabled = false;
        settings.storage_lease_duration = Duration::from_secs(30);
        settings.control_timeout = Some(Duration::from_secs(10));
        settings.admission_timeout = Duration::from_secs(10);
        let hosts = [
            Host::with_settings(gate.clone(), 1, settings.clone()).await,
            Host::with_settings(gate.clone(), 2, settings).await,
        ];
        Self {
            inner,
            gate,
            hosts,
            plans: 0,
        }
    }

    async fn explore(&mut self, scripts: [&[Call]; 2]) -> usize {
        let mut pending = vec![Vec::new()];
        let mut runs = 0;
        while let Some(prefix) = pending.pop() {
            let trace = self.run(scripts, &prefix).await;
            runs += 1;
            for step in prefix.len()..trace.len() {
                let (enabled, chosen) = &trace[step];
                let taken: Vec<usize> = trace[..step].iter().map(|(_, pid)| *pid).collect();
                for other in enabled.iter().filter(|pid| *pid != chosen) {
                    pending.push([taken.clone(), vec![*other]].concat());
                }
            }
        }
        runs
    }

    /// 每次交错使用独立载荷生成新计划 id；预置一条待认领的 format 2 计划记录，游标置于积压起点。
    async fn plant(&mut self) -> (Probe, StoredCronSchedule, i64) {
        self.plans += 1;
        let probe = Probe {
            wait: false,
            failures: 1_000 + self.plans,
        };
        let origin = self.inner.clock_unix_ms().await.unwrap();
        let expression = CronSchedule::parse_normalized(SEVEN).unwrap();
        let current = self.hosts[0]
            .service
            .schedule_cron(expression, probe.clone())
            .await
            .unwrap();
        let record = self.inner.get_cron(current.id()).await.unwrap().unwrap();
        assert_eq!(
            current.cancel().await.unwrap(),
            CronCancelOutcome::Cancelled
        );
        let mut input = record.admission.input.to_vec();
        assert_eq!(input[0], 4);
        input[0] = 2;
        let admission = CronAdmission {
            fingerprint: blake3::derive_key("kxed.task.cron.template.v1", &input),
            input: input.into(),
            first_due_unix_ms: origin - BACKLOG_MS,
            actor: Actor::system(),
            ..record.admission
        };
        let unclaimed = self.inner.register_cron(admission).await.unwrap();
        (probe, unclaimed, origin)
    }

    async fn run(&mut self, scripts: [&[Call]; 2], prefix: &[usize]) -> Trace {
        let (probe, unclaimed, origin) = self.plant().await;
        let id = unclaimed.admission.id;
        let handle = self.hosts[1].service.lookup_cron::<Probe>(id).await;
        let handle = handle.unwrap();
        self.gate.log.lock().unwrap().clear();
        let (events, mut inbox) = mpsc::unbounded_channel();
        let mut tasks = Vec::new();
        for (pid, script) in scripts.iter().enumerate() {
            let process = Process {
                pid,
                service: self.hosts[pid].service.clone(),
                gate: self.gate.clone(),
                probe: probe.clone(),
                unclaimed: handle.clone(),
                id,
                origin,
            };
            let lane = Lane {
                pid,
                events: events.clone(),
            };
            tasks.push(tokio::spawn(run_as(lane, process.perform(script.to_vec()))));
        }
        drop(events);
        let trace = drive(&mut inbox, prefix).await;
        let mut performed: Performed = Vec::new();
        for task in tasks {
            performed.extend(task.await.unwrap());
        }
        let last = self.inner.get_cron(id).await.unwrap().unwrap();
        let last = view(&last, origin);
        let (records, handles): (Vec<Record>, Vec<_>) = performed.into_iter().unzip();
        let mut closing = Vec::new();
        for handle in handles.into_iter().flatten() {
            closing.push(handle.cancel().await.unwrap());
        }
        let context = format!("{scripts:?} {trace:?} {records:#?} {last:?} {closing:?}");
        invariants(&records, last, &context);
        assert!(
            spec::linearizable(&records, last, &closing),
            "没有线性化顺序能复现观测：{context}"
        );
        trace
    }
}

/// 调度方只在所有进程都停在存储调用或已结束时选下一个放行者，放行后等它再次停下或结束。
async fn drive(inbox: &mut mpsc::UnboundedReceiver<Event>, prefix: &[usize]) -> Trace {
    let mut parked = [None, None];
    let mut moving = parked.len();
    let mut trace = Trace::new();
    loop {
        for _ in 0..moving {
            let event = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, inbox.recv());
            match event.await.unwrap().unwrap() {
                Event::Parked(pid, resume) => parked[pid] = Some(resume),
                Event::Finished => {}
            }
        }
        let enabled: Vec<usize> = (0..parked.len())
            .filter(|pid| parked[*pid].is_some())
            .collect();
        let Some(first) = enabled.first() else {
            return trace;
        };
        let chosen = prefix.get(trace.len()).copied().unwrap_or(*first);
        assert!(enabled.contains(&chosen), "replay diverged at {trace:?}");
        parked[chosen].take().unwrap().send(()).unwrap();
        trace.push((enabled, chosen));
        moving = 1;
    }
}

/// 不依赖模型的直接判据：已推进的触发点从游标排除；无取消介入时 7 field 认领保留全部积压。
fn invariants(records: &[Record], last: View, context: &str) {
    assert!(
        records.iter().all(|record| !record.ops.is_empty()),
        "{context}"
    );
    let mut fired = Vec::new();
    let mut read = [None, None];
    for record in records {
        match (&record.seen, read[record.pid]) {
            (Seen::Read(seen), _) => read[record.pid] = seen.cursor,
            (Seen::Advanced(true), Some(Cursor::Backlog(k))) => fired.push(k),
            _ => {}
        }
    }
    if let Some(Cursor::Backlog(next)) = last.cursor {
        assert!(
            fired.iter().all(|k| *k < next),
            "重复 occurrence：{context}"
        );
    }
    let cancelled = records
        .iter()
        .any(|record| record.seen == Seen::Cancel(CronCancelOutcome::Cancelled));
    if !cancelled && last.sem == Sem::Seven {
        let kept = Some(Cursor::Backlog(fired.len() as i64));
        assert_eq!(last.cursor, kept, "积压丢失：{context}");
    }
}
