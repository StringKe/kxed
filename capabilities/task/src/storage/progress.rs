/// Map 与 MapReduce 一批 child 的进度：`TaskHandle::progress` 读到的计数，各进程经 Task 存储看到同一份。
/// map 阶段还在 emit 时 `total` 会继续增长；`sealed` 之后总数不再变化。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BatchProgress {
    pub total: u32,
    pub sealed: bool,
    pub succeeded: u32,
    /// `Failed`、`DeadlineExceeded` 与 `Lost` 的 child。
    pub failed: u32,
    pub cancelled: u32,
}

impl BatchProgress {
    pub const fn finished_children(&self) -> u32 {
        self.succeeded
            .saturating_add(self.failed)
            .saturating_add(self.cancelled)
    }

    pub const fn pending(&self) -> u32 {
        self.total.saturating_sub(self.finished_children())
    }

    /// 已 seal 且全部 child 已结束；之后 root 进入 reduce 或直接结算，`.then` 与 `.catch` 随 root 结算接纳。
    pub const fn is_finished(&self) -> bool {
        self.sealed && self.pending() == 0
    }

    /// 已结束 child 占总数的百分比，没有 child 时为 0。
    pub fn percent(&self) -> u8 {
        if self.total == 0 {
            return 0;
        }
        let done = u64::from(self.finished_children()) * 100 / u64::from(self.total);
        u8::try_from(done.min(100)).unwrap_or(100)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_derive_pending_and_completion() {
        let progress = BatchProgress {
            total: 4,
            sealed: true,
            succeeded: 2,
            failed: 1,
            cancelled: 0,
        };
        assert_eq!((progress.pending(), progress.percent()), (1, 75));
        assert!(!progress.is_finished());
        let done = BatchProgress {
            cancelled: 1,
            ..progress
        };
        assert!(done.is_finished() && done.percent() == 100);
        assert_eq!(BatchProgress::default().percent(), 0);
    }
}
