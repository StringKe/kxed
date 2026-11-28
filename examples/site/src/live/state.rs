//! 演示用的进程内状态：任务进度、事件的执行记录与计划的触发记录。条数都有上限，重启即丢。

use kxed::task::TaskId;
use kxed::tokio::sync::watch;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Steps {
    pub done: u32,
    pub total: u32,
    pub attempt: u32,
}

struct Run {
    progress: Steps,
    expires: Instant,
    finished: bool,
}

/// 全站同时排队与执行的演示任务数上限，以及保留的进度条数。
pub const MAX_ACTIVE: usize = 12;
const MAX_RUNS: usize = 64;
/// 一条任务最迟在这个时间内结束（含一次重试），到点后不再占名额，页面关闭或进程换代也不会留下占位。
pub const RUN_TTL: Duration = Duration::from_secs(20);

#[derive(Default)]
pub struct Board {
    runs: Mutex<Runs>,
}

#[derive(Default)]
struct Runs {
    entries: HashMap<TaskId, Run>,
    order: VecDeque<TaskId>,
    /// 已提交、任务还没上报第一步的占位；与 `entries` 同一把锁，占位与执行按同一个计数判定。
    reserved: Vec<Instant>,
}

impl Runs {
    /// 排队与执行中的条数：已预约的也算，任务真正跑起来之前不会再被放进来一条。
    fn active(&self, now: Instant) -> usize {
        self.reserved
            .iter()
            .filter(|expires| **expires > now)
            .count()
            + self
                .entries
                .values()
                .filter(|run| !run.finished && run.expires > now)
                .count()
    }

    fn reserve(&mut self, now: Instant) -> bool {
        self.reserved.retain(|expires| *expires > now);
        if self.active(now) >= MAX_ACTIVE {
            return false;
        }
        self.reserved.push(now + RUN_TTL);
        true
    }

    /// 新任务第一次上报时接管一个占位，之后的步骤与重试沿用同一条记录；占位已过期时照常登记。
    fn entry(&mut self, id: TaskId, now: Instant) -> &mut Run {
        if !self.entries.contains_key(&id) {
            self.reserved.pop();
            self.order.push_back(id);
            while self.order.len() > MAX_RUNS {
                if let Some(oldest) = self.order.pop_front() {
                    self.entries.remove(&oldest);
                }
            }
        }
        self.entries.entry(id).or_insert(Run {
            progress: Steps::default(),
            expires: now + RUN_TTL,
            finished: false,
        })
    }
}

impl Board {
    /// 提交前在同一把锁里判定并占一个名额；任务第一次上报时接管它，没提交成功时 `release` 还回来。
    pub fn reserve(&self, now: Instant) -> bool {
        locked(&self.runs).reserve(now)
    }

    pub fn release(&self) {
        locked(&self.runs).reserved.pop();
    }

    /// 任务可能在页面登记它之前就开始执行，所以登记与上报都是 upsert。
    pub fn step(&self, id: TaskId, progress: Steps, now: Instant) {
        locked(&self.runs).entry(id, now).progress = progress;
    }

    pub fn finish(&self, id: TaskId) {
        if let Some(run) = locked(&self.runs).entries.get_mut(&id) {
            run.finished = true;
        }
    }

    pub fn progress(&self, id: TaskId) -> Option<Steps> {
        locked(&self.runs).entries.get(&id).map(|run| run.progress)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub event: u64,
    pub handler: &'static str,
    pub detail: String,
}

/// 全站每分钟最多发布 60 次、每次 3 条记录，最近一分钟的 180 条都留得下；更早的事件被挤出后页面显示已淘汰。
const MAX_ENTRIES: usize = 256;

#[derive(Default)]
pub struct Journal {
    next: AtomicU64,
    views: AtomicU64,
    entries: Mutex<VecDeque<Entry>>,
    trimmed: AtomicBool,
}

impl Journal {
    pub fn next_event(&self) -> u64 {
        self.next.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// 全站累计发布的次数，由其中一个订阅者累加。
    pub fn count_view(&self) -> u64 {
        self.views.fetch_add(1, Ordering::Relaxed) + 1
    }

    pub fn record(&self, event: u64, handler: &'static str, detail: String) {
        let mut entries = locked(&self.entries);
        entries.push_back(Entry {
            event,
            handler,
            detail,
        });
        while entries.len() > MAX_ENTRIES {
            entries.pop_front();
            self.trimmed.store(true, Ordering::Relaxed);
        }
    }

    pub fn of(&self, events: &[u64]) -> Vec<Entry> {
        locked(&self.entries)
            .iter()
            .filter(|entry| events.contains(&entry.event))
            .cloned()
            .collect()
    }

    /// 还留着记录的最早事件编号；比它小的事件已被后来的发布挤出，页面对着它不能一直等下去。
    /// 记录按写入顺序排而不是按事件编号，没淘汰过时队首可能是较新的事件，所以只在真淘汰过之后才给出。
    pub fn oldest(&self) -> Option<u64> {
        let entries = locked(&self.entries);
        self.trimmed
            .load(Ordering::Relaxed)
            .then(|| entries.front().map(|entry| entry.event))
            .flatten()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Beat {
    pub count: u64,
    pub last: Option<SystemTime>,
}

#[derive(Default)]
pub struct Pulse {
    beat: Mutex<Beat>,
    fired: watch::Sender<u64>,
}

impl Pulse {
    pub fn fire(&self, at: SystemTime) {
        let count = {
            let mut beat = locked(&self.beat);
            beat.count += 1;
            beat.last = Some(at);
            beat.count
        };
        self.fired.send_replace(count);
    }

    pub fn beat(&self) -> Beat {
        *locked(&self.beat)
    }

    /// 计划每触发一次推一个值；页面只在触发时刷新，倒计时由浏览器自己按上次触发时间数。
    pub fn fired(&self) -> watch::Receiver<u64> {
        self.fired.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(byte: u8) -> TaskId {
        TaskId::from_bytes([byte; 16])
    }

    #[test]
    fn finished_and_expired_runs_free_their_place_in_the_queue() {
        let board = Board::default();
        let start = Instant::now();
        for byte in 0..MAX_ACTIVE as u8 {
            board.step(id(byte), Steps::default(), start);
        }
        assert!(!board.reserve(start));
        board.finish(id(0));
        assert!(board.reserve(start));
        board.step(id(100), Steps::default(), start);
        assert!(!board.reserve(start));
        assert!(board.reserve(start + RUN_TTL), "unfinished runs expire");
    }

    #[test]
    fn progress_is_kept_for_a_bounded_number_of_runs() {
        let board = Board::default();
        let now = Instant::now();
        for byte in 0..=MAX_RUNS as u8 {
            board.step(
                id(byte),
                Steps {
                    done: 1,
                    total: 2,
                    attempt: 1,
                },
                now,
            );
        }
        assert_eq!(board.progress(id(0)), None, "the oldest run was dropped");
        assert_eq!(board.progress(id(MAX_RUNS as u8)).map(|p| p.done), Some(1));
    }

    #[test]
    fn a_reservation_holds_a_place_until_the_task_reports_or_gives_it_back() {
        let board = Board::default();
        let start = Instant::now();
        for _ in 0..MAX_ACTIVE {
            assert!(board.reserve(start));
        }
        assert!(!board.reserve(start), "queued runs are counted");
        board.release();
        assert!(board.reserve(start));
        assert!(!board.reserve(start), "the released place was taken again");
        let first = MAX_ACTIVE as u8;
        board.step(id(first), Steps::default(), start);
        board.finish(id(first));
        assert!(board.reserve(start), "finishing frees a place");
        assert!(
            board.reserve(start + RUN_TTL),
            "unreported reservations expire"
        );
    }

    #[test]
    fn the_journal_keeps_the_latest_entries_and_selects_by_event() {
        let journal = Journal::default();
        journal.record(4, "tally", "view 4".to_owned());
        journal.record(3, "tally", "view 3".to_owned());
        assert_eq!(
            journal.oldest(),
            None,
            "nothing was pushed out, so event 3 is still pending rather than gone"
        );
        let journal = Journal::default();
        for event in 1..=(MAX_ENTRIES as u64 + 5) {
            journal.record(event, "tally", format!("view {event}"));
        }
        assert!(
            journal.of(&[1]).is_empty(),
            "the oldest entries were dropped"
        );
        let last = MAX_ENTRIES as u64 + 5;
        assert_eq!(journal.of(&[last])[0].detail, format!("view {last}"));
        assert_eq!(
            journal.oldest(),
            Some(6),
            "events 1 to 5 were pushed out by the kept entries"
        );
    }

    #[test]
    fn the_pulse_counts_every_firing_and_remembers_the_last_one() {
        let pulse = Pulse::default();
        assert_eq!(pulse.beat(), Beat::default());
        let at = SystemTime::now();
        pulse.fire(at);
        pulse.fire(at);
        assert_eq!(
            pulse.beat(),
            Beat {
                count: 2,
                last: Some(at)
            }
        );
    }

    #[kxed::tokio::test]
    async fn every_firing_is_pushed_to_the_pages_watching_the_schedule() {
        let pulse = Pulse::default();
        let mut fired = pulse.fired();
        pulse.fire(SystemTime::now());
        pulse.fire(SystemTime::now());
        fired.changed().await.expect("the process keeps the sender");
        assert_eq!(*fired.borrow_and_update(), 2);
    }
}
