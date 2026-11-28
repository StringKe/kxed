use kxed_runtime::task::CronCancelOutcome;

/// 模板语义：待认领的 format 2 记录、7 field 认领写下的 format 4、5 field 认领写下的 format 3。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Sem {
    Format2,
    Seven,
    Five,
}

/// `Backlog(k)` 是 format 2 记录积压中的第 k 个触发点；`Fresh` 是从认领或重建时刻起算的游标。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Cursor {
    Backlog(i64),
    Fresh,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct View {
    pub sem: Sem,
    pub cancelled: bool,
    pub cursor: Option<Cursor>,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Call {
    Schedule(Sem),
    /// 认领前经 `lookup_cron` 取得、绑定初始代次的句柄。
    CancelUnclaimed,
    Read,
    Advance,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Seen {
    Scheduled,
    Conflict,
    Cancel(CronCancelOutcome),
    Read(View),
    Advanced(bool),
    Failed(String),
}

/// 一次服务调用：`ops` 是它发出的计划读写在全局执行顺序中的位置，线性化点只能落在其中之一。
#[derive(Clone, Debug)]
pub(super) struct Record {
    pub pid: usize,
    pub call: Call,
    pub seen: Seen,
    pub ops: Vec<usize>,
}

#[derive(Clone)]
struct Model {
    generation: u32,
    view: View,
    minted: u32,
    reads: [Option<(u32, View)>; 2],
}

impl Model {
    fn new() -> Self {
        Self {
            generation: 0,
            view: View {
                sem: Sem::Format2,
                cancelled: false,
                cursor: Some(Cursor::Backlog(0)),
            },
            minted: 0,
            reads: [None, None],
        }
    }

    fn apply(&mut self, pid: usize, call: Call) -> (Seen, Option<u32>) {
        match call {
            Call::Schedule(sem) if self.view.cancelled || self.view.sem == Sem::Format2 => {
                let cursor = match (self.view.cancelled, sem) {
                    (false, Sem::Seven) => self.view.cursor,
                    _ => Some(Cursor::Fresh),
                };
                self.minted += 1;
                self.generation = self.minted;
                self.view = View {
                    sem,
                    cancelled: false,
                    cursor,
                };
                (Seen::Scheduled, Some(self.generation))
            }
            Call::Schedule(sem) if self.view.sem == sem => (Seen::Scheduled, Some(self.generation)),
            Call::Schedule(_) => (Seen::Conflict, None),
            Call::CancelUnclaimed => (Seen::Cancel(self.cancel(0, true)), None),
            Call::Read => {
                self.reads[pid] = Some((self.generation, self.view));
                (Seen::Read(self.view), None)
            }
            Call::Advance => {
                let (generation, read) = self.reads[pid].expect("advance follows a read");
                let fires = !self.view.cancelled
                    && self.generation == generation
                    && self.view.cursor == read.cursor;
                if let (true, Some(Cursor::Backlog(k))) = (fires, read.cursor) {
                    self.view.cursor = Some(Cursor::Backlog(k + 1));
                }
                (Seen::Advanced(fires), None)
            }
        }
    }

    fn cancel(&mut self, generation: u32, claimable: bool) -> CronCancelOutcome {
        if self.view.cancelled {
            CronCancelOutcome::AlreadyCancelled
        } else if self.generation == generation {
            self.view.cancelled = true;
            self.view.cursor = None;
            CronCancelOutcome::Cancelled
        } else if claimable {
            CronCancelOutcome::Superseded
        } else {
            CronCancelOutcome::AlreadyCancelled
        }
    }
}

/// 按给定线性化点依次执行模型，判断它是否复现每次观测与终态；`closing` 是结束后按调用顺序取消各成功 handle 的结局。
fn replay(records: &[Record], points: &[usize], last: View, closing: &[CronCancelOutcome]) -> bool {
    let mut order: Vec<usize> = (0..records.len()).collect();
    order.sort_by_key(|index| points[*index]);
    let mut model = Model::new();
    let mut handles = vec![None; records.len()];
    for index in order {
        let record = &records[index];
        let (seen, handle) = model.apply(record.pid, record.call);
        if seen != record.seen {
            return false;
        }
        handles[index] = handle;
    }
    if model.view != last {
        return false;
    }
    let expected: Vec<_> = handles
        .into_iter()
        .flatten()
        .map(|generation| model.cancel(generation, false))
        .collect();
    expected == closing
}

/// 线性化检查：存在一组落在各调用自身存储操作上的线性化点，使模型逐一复现观测、终态与结束时的取消结局。
pub(super) fn linearizable(records: &[Record], last: View, closing: &[CronCancelOutcome]) -> bool {
    let mut choice = vec![0; records.len()];
    loop {
        let points: Vec<usize> = records
            .iter()
            .zip(&choice)
            .map(|(record, pick)| record.ops[*pick])
            .collect();
        if replay(records, &points, last, closing) {
            return true;
        }
        let Some(slot) =
            (0..records.len()).find(|slot| choice[*slot] + 1 < records[*slot].ops.len())
        else {
            return false;
        };
        choice[slot] += 1;
        choice[..slot].fill(0);
    }
}
