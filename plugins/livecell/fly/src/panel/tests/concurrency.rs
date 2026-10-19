use crate::panel::{Panel, PanelAccess};
use crate::resource::tests::support::Notes;
use crate::{
    authorize_bounded, ResourceAccess, ResourceContract, ResourceError, ResourceRoutes,
    AUTHORIZE_CONCURRENCY,
};
use kxed_livecell_sdui::infolist::Infolist;
use kxed_livecell_sdui::schema::Schema;
use kxed_livecell_sdui::table::{Records, Table, TableState};
use kxed_livecell_sdui::{LivecellRuntime, Viewer};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// 只实现单路径 `allows`，页面因此走 `allows_paths` 默认实现；让出一次调度使同批裁决重叠。
#[derive(Default)]
struct Gate {
    in_flight: AtomicUsize,
    peak: AtomicUsize,
}

impl PanelAccess for Gate {
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
        let now = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak.fetch_max(now, Ordering::SeqCst);
        tokio::task::yield_now().await;
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
        Ok(true)
    }
}

/// 每个 `N` 是一个独立 Resource 类型与导航条目，列表可见性都落到同一份 `Notes::access`。
struct Probe<const N: usize>(Notes);

fn probe<const N: usize>(notes: &Notes) -> impl Fn() -> Probe<N> + Send + Sync + 'static {
    let notes = notes.clone();
    move || Probe(notes.clone())
}

impl<const N: usize> ResourceContract for Probe<N> {
    type Record = Value;
    type Id = u64;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new(format!("/probe-{N}"))
    }

    fn label() -> String {
        format!("Probe {N}")
    }

    fn table(state: &TableState) -> Table {
        Notes::table(state)
    }

    fn form() -> Schema {
        Notes::form()
    }

    fn infolist(record: &Value) -> Infolist {
        Notes::infolist(record)
    }

    fn record_value(record: &Value) -> Value {
        Notes::record_value(record)
    }

    fn record_id(record: &Value) -> u64 {
        Notes::record_id(record)
    }

    async fn access(
        &self,
        viewer: &Viewer,
        id: Option<&u64>,
    ) -> Result<ResourceAccess, ResourceError> {
        self.0.access(viewer, id).await
    }

    fn records(&self, viewer: &Viewer) -> Records {
        self.0.records(viewer)
    }

    async fn find(&self, viewer: &Viewer, id: &u64) -> Result<Value, ResourceError> {
        self.0.find(viewer, id).await
    }

    async fn create(&self, viewer: &Viewer, data: &Value) -> Result<u64, ResourceError> {
        self.0.create(viewer, data).await
    }

    async fn update(&self, viewer: &Viewer, id: &u64, data: &Value) -> Result<(), ResourceError> {
        self.0.update(viewer, id, data).await
    }

    async fn delete(&self, viewer: &Viewer, id: &u64) -> Result<(), ResourceError> {
        self.0.delete(viewer, id).await
    }
}

#[tokio::test]
async fn panel_navigation_decisions_stay_within_the_authorize_bound() {
    let gate = Arc::new(Gate::default());
    let notes = Notes::with_rows(0);
    let runtime = LivecellRuntime::default();
    Panel::new("admin", "/admin", gate.clone())
        .resource(probe::<0>(&notes))
        .resource(probe::<1>(&notes))
        .resource(probe::<2>(&notes))
        .resource(probe::<3>(&notes))
        .resource(probe::<4>(&notes))
        .resource(probe::<5>(&notes))
        .resource(probe::<6>(&notes))
        .resource(probe::<7>(&notes))
        .resource(probe::<8>(&notes))
        .resource(probe::<9>(&notes))
        .resource(probe::<10>(&notes))
        .resource(probe::<11>(&notes))
        .register(&runtime)
        .unwrap();
    let mounted = runtime
        .mount("/admin/probe-0", None, Viewer::authenticated("alice"))
        .await
        .unwrap();
    assert!(mounted
        .html
        .__rendered()
        .contains("href=\"/admin/probe-11\""));
    assert_eq!(gate.peak.load(Ordering::SeqCst), AUTHORIZE_CONCURRENCY);
    assert_eq!(notes.access_peak(), AUTHORIZE_CONCURRENCY);
}

/// 第 1 条裁决要等暂停时钟拨过一次，其余立即返回：排在上限之后的那条在第 1 条完成前就开始，结果仍按输入顺序。
#[tokio::test(start_paused = true)]
async fn a_slow_decision_does_not_hold_back_the_decisions_queued_behind_it() {
    let first_done = Arc::new(AtomicBool::new(false));
    let late_started_first = Arc::new(AtomicBool::new(false));
    let last = AUTHORIZE_CONCURRENCY;
    let checks = (0..=last).map(|index| {
        let first_done = first_done.clone();
        let late_started_first = late_started_first.clone();
        async move {
            if index == 0 {
                tokio::time::sleep(Duration::from_millis(1)).await;
                first_done.store(true, Ordering::SeqCst);
            } else if index == last {
                late_started_first.store(!first_done.load(Ordering::SeqCst), Ordering::SeqCst);
            }
            tokio::task::yield_now().await;
            Ok::<usize, ()>(index)
        }
    });
    let decided = authorize_bounded(checks).await.unwrap();
    assert_eq!(decided, (0..=last).collect::<Vec<_>>());
    assert!(late_started_first.load(Ordering::SeqCst));
}
