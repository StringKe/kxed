use super::{Notes, NotesData};
use crate::fly::{ResourceAccess, ResourceError};
use serde_json::json;

/// 同时在途的裁决数与其峰值，用来区分串行、限量并发与无上限并发。
#[derive(Default)]
pub struct InFlight {
    current: usize,
    peak: usize,
    window: usize,
    window_at_run: Option<usize>,
}

/// 每个 event 以列表级 `access` 开头，窗口从那里起算，到 `run_action` 截止，只覆盖动作执行前的授权，不混入 event 前后按整页重算的动作裁决。
impl InFlight {
    pub(super) fn open_window(&mut self) {
        self.window = self.current;
    }

    pub(super) fn close_window(&mut self) {
        self.window_at_run = Some(self.window);
    }
}

impl Notes {
    /// 一张有 `count` 行的表，用来观察整页授权的在途数量。
    pub fn with_rows(count: u64) -> Self {
        let notes = Self::default();
        {
            let mut data = notes.data();
            data.rows = (1..=count)
                .map(|id| json!({"id": id, "title": format!("Note {id}")}))
                .collect();
            data.next_id = count + 1;
            data.access = ResourceAccess::all();
        }
        notes
    }

    /// 下一次 `create` 照常写入集合后仍返回 `error`，模拟 COMMIT 已生效而回执丢失。
    pub fn fail_next_create(&self, error: ResourceError) {
        self.data().create_failure = Some(error);
    }

    pub fn fail_next_delete(&self, error: ResourceError) {
        self.data().delete_failure = Some(error);
    }

    pub fn access_peak(&self) -> usize {
        self.data().access_load.peak
    }

    pub fn action_peak(&self) -> usize {
        self.data().action_load.peak
    }

    pub fn action_peak_before_run(&self) -> Option<usize> {
        self.data().action_load.window_at_run
    }

    /// 让出一次调度，使同批发起的裁决在这里重叠，峰值才能反映真实并发度。
    pub(super) async fn track(&self, load: fn(&mut NotesData) -> &mut InFlight) {
        {
            let mut data = self.data();
            let load = load(&mut data);
            load.current += 1;
            load.peak = load.peak.max(load.current);
            load.window = load.window.max(load.current);
        }
        tokio::task::yield_now().await;
        load(&mut self.data()).current -= 1;
    }
}
