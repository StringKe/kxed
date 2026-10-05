use crate::panel::{Panel, PanelAccess, PanelFuture};
use crate::resource::tests::support::Notes;
use crate::{
    ResourceAccess, ResourceContract, ResourceFuture, ResourceRoutes, AUTHORIZE_CONCURRENCY,
};
use kxed_livecell_sdui::infolist::Infolist;
use kxed_livecell_sdui::schema::Schema;
use kxed_livecell_sdui::table::{RecordSource, Table, TableState};
use kxed_livecell_sdui::{LivecellRuntime, Viewer};
use serde_json::Value;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// 只实现单路径 `allows`，页面因此走 `allows_paths` 默认实现；让出一次调度使同批裁决重叠。
#[derive(Default)]
struct Gate {
    in_flight: AtomicUsize,
    peak: AtomicUsize,
}

impl PanelAccess for Gate {
    fn allows<'a>(&'a self, _: &'a str, _: &'a Viewer, _: &'a str) -> PanelFuture<'a, bool> {
        Box::pin(async move {
            let now = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            self.peak.fetch_max(now, Ordering::SeqCst);
            tokio::task::yield_now().await;
            self.in_flight.fetch_sub(1, Ordering::SeqCst);
            Ok(true)
        })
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

    fn access<'a>(
        &'a self,
        viewer: &'a Viewer,
        id: Option<&'a u64>,
    ) -> ResourceFuture<'a, ResourceAccess> {
        self.0.access(viewer, id)
    }

    fn records(&self, viewer: &Viewer) -> Arc<dyn RecordSource> {
        self.0.records(viewer)
    }

    fn find<'a>(&'a self, viewer: &'a Viewer, id: &'a u64) -> ResourceFuture<'a, Value> {
        self.0.find(viewer, id)
    }

    fn create<'a>(&'a self, viewer: &'a Viewer, data: &'a Value) -> ResourceFuture<'a, u64> {
        self.0.create(viewer, data)
    }

    fn update<'a>(
        &'a self,
        viewer: &'a Viewer,
        id: &'a u64,
        data: &'a Value,
    ) -> ResourceFuture<'a, ()> {
        self.0.update(viewer, id, data)
    }

    fn delete<'a>(&'a self, viewer: &'a Viewer, id: &'a u64) -> ResourceFuture<'a, ()> {
        self.0.delete(viewer, id)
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
