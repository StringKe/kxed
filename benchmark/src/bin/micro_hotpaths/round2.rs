//! Round 2 热路径微基准：SDUI 树形构造/表体渲染/勾选联动，以及内存会话存储与进程内限流器的多线程争用。

use kxed::App;
use kxed::app::AppCtxAccess as _;
use kxed::config::ConfigLoader;
use kxed::plugins::livecell::RenderCtx;
use kxed::plugins::livecell::sdui::table::query::{MAX_PER_PAGE, TableQuery};
use kxed::plugins::livecell::sdui::table::records::{
    Record, RecordError, RecordPage, RecordSource, tree_records,
};
use kxed::plugins::livecell::sdui::table::state::{KEY_SELECTED, TABLE_FIELD_ROOT, TableState};
use kxed::plugins::livecell::sdui::table::{Table, TextColumn};
use kxed::plugins::livecell::sdui::tree::{TreeNode, conduct};
use kxed::plugins::livecell::sdui::{
    ComponentEvent, ComponentOperation, RenderOperation, Schema, SchemaRender as _, Viewer,
};
use kxed::plugins::security::{RateLimiter, RateQuota, SecurityPlugin};
use kxed::plugins::session::{
    MemorySessionStore, SessionBackend, SessionClass, SessionKey, StoredRecord,
};
use kxed::serde_json::{Value, json};
use std::hint::black_box;
use std::str::FromStr;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

pub(crate) async fn run() {
    bench_sdui_tree_records();
    bench_sdui_table_tree_render().await;
    bench_sdui_tree_conduct();
    bench_rate_limiter_concurrent().await;
    bench_memory_session_concurrent().await;
}

fn bench_sdui_tree_records() {
    let n = 5_000usize;
    let rows: Vec<Value> = (1..=n)
        .map(|i| {
            let parent = if i <= 20 { Value::Null } else { json!(i / 3) };
            json!({ "id": i, "name": format!("node-{i}"), "parent_id": parent })
        })
        .collect();
    let iters = 20usize;
    let started = Instant::now();
    for _ in 0..iters {
        let built = tree_records(rows.clone(), "id", "parent_id");
        black_box(built);
    }
    let ms = started.elapsed().as_secs_f64() * 1_000.0;
    println!(
        "SDUI_TREE_RECORDS n={n} iters={iters} total_ms={ms:.3} per_op_us={:.3}",
        ms * 1_000.0 / iters as f64
    );
}

struct StaticTreeSource(Vec<Record>);

impl RecordSource for StaticTreeSource {
    async fn load(&self, _query: &TableQuery) -> Result<RecordPage, RecordError> {
        Ok(RecordPage::new(self.0.clone()))
    }
}

async fn bench_sdui_table_tree_render() {
    let n = 1_000usize;
    let rows: Vec<Value> = (1..=n)
        .map(|i| {
            let parent = if i <= 10 { Value::Null } else { json!(i / 2) };
            json!({ "id": i, "name": format!("row-{i}"), "parent_id": parent })
        })
        .collect();
    let records = tree_records(rows, "id", "parent_id");
    let mut state = TableState::new("files", Arc::new(StaticTreeSource(records)))
        .with_defaults(TableQuery::new().with_per_page(100).with_tree("parent_id"));
    state.read_location("/files", None);
    state.load().await;
    let expanded: Vec<Value> = (1..=n / 2).map(|i| json!(i.to_string())).collect();
    let expand_value = Value::Array(expanded);
    let _ = state.apply_event(&ComponentEvent {
        target: state.expanded_target(),
        payload: json!({ "value": expand_value }),
        operation: ComponentOperation::Update {
            value: expand_value,
        },
    });
    let selected: Vec<Value> = (1..=n).step_by(2).map(|i| json!(i.to_string())).collect();
    let store = json!({ (TABLE_FIELD_ROOT): { "files": { (KEY_SELECTED): selected } } });
    let selected = state.selection(&store).len();
    assert_eq!(selected, (n / 2).min(MAX_PER_PAGE as usize));
    let viewer = Viewer::anonymous();
    let iters = 10usize;
    let started = Instant::now();
    let mut rendered_rows = 0usize;
    for _ in 0..iters {
        let base_ctx = RenderCtx::new("bench", 0);
        let ctx = base_ctx.with_schema(&store, &viewer, RenderOperation::Direct);
        let html = ctx.render_to_string(
            Schema::new().component(
                Table::make(&state)
                    .column(TextColumn::make("name"))
                    .selectable(),
            ),
        );
        rendered_rows = html.matches("data-livecell-key=\"row:").count();
        black_box(html);
    }
    let ms = started.elapsed().as_secs_f64() * 1_000.0;
    println!(
        "SDUI_TABLE_TREE_RENDER n={n} rendered_rows={rendered_rows} selected={selected} iters={iters} total_ms={ms:.3} per_op_us={:.3}",
        ms * 1_000.0 / iters as f64
    );
}

fn build_deep_tree(depth: usize) -> Vec<TreeNode> {
    let mut node = TreeNode::new(format!("n-{depth}"), format!("Node {depth}")).leaf();
    for i in (1..depth).rev() {
        node = TreeNode::new(format!("n-{i}"), format!("Node {i}")).children([node]);
    }
    vec![node]
}

fn bench_sdui_tree_conduct() {
    let n = 2_000usize;
    let nodes = build_deep_tree(n);
    let keys: Vec<String> = (1..=n).map(|i| format!("n-{i}")).collect();
    let iters = 20usize;
    let started = Instant::now();
    for _ in 0..iters {
        let state = conduct(&nodes, keys.iter().cloned());
        black_box(state);
    }
    let ms = started.elapsed().as_secs_f64() * 1_000.0;
    println!(
        "SDUI_TREE_CONDUCT n={n} iters={iters} total_ms={ms:.3} per_op_us={:.3}",
        ms * 1_000.0 / iters as f64
    );
}

async fn bench_rate_limiter_concurrent() {
    let running = App::new()
        .config(ConfigLoader::testing())
        .plugin(SecurityPlugin::new())
        .start()
        .await
        .expect("start security");
    let limiter = running
        .state::<RateLimiter>()
        .expect("rate limiter")
        .clone();
    let quota = RateQuota::new("bench_api", 1_000_000, 1_000_000);
    let threads = 16usize;
    let ops_per_thread = 25_000usize;
    let keys: Arc<Vec<String>> = Arc::new((0..4_096).map(|i| format!("user:{i}")).collect());
    let started = Instant::now();
    let mut handles = Vec::with_capacity(threads);
    for tid in 0..threads {
        let limiter = limiter.clone();
        let quota = quota.clone();
        let keys = Arc::clone(&keys);
        handles.push(tokio::spawn(async move {
            for i in 0..ops_per_thread {
                let key = &keys[(tid * 257 + i) & 4095];
                let status = limiter.hit(&quota, key, 1).await.expect("hit");
                black_box(status);
            }
        }));
    }
    for handle in handles {
        handle.await.expect("join");
    }
    let total_ops = threads * ops_per_thread;
    let secs = started.elapsed().as_secs_f64();
    println!(
        "RATE_LIMITER_CONCURRENT threads={threads} ops={total_ops} total_ms={:.3} ops_per_sec={:.0}",
        secs * 1_000.0,
        total_ops as f64 / secs
    );
    running.shutdown().await.expect("shutdown");
}

async fn bench_memory_session_concurrent() {
    let store = Arc::new(MemorySessionStore::new(4_096, 4_096));
    let keys: Arc<Vec<SessionKey>> = Arc::new(
        (0..1_024)
            .map(|i| SessionKey::from_str(&format!("{i:064x}")).expect("session key"))
            .collect(),
    );
    let record = StoredRecord {
        bytes: vec![0xAB; 256],
        expiry: (SystemTime::now() + Duration::from_secs(3600)).into(),
        class: SessionClass::Authenticated,
    };
    for &key in keys.iter() {
        store.create(key, &record).await.expect("create");
    }
    let threads = 16usize;
    let ops_per_thread = 25_000usize;
    let started = Instant::now();
    let mut handles = Vec::with_capacity(threads);
    for tid in 0..threads {
        let store = Arc::clone(&store);
        let keys = Arc::clone(&keys);
        handles.push(tokio::spawn(async move {
            for i in 0..ops_per_thread {
                let key = keys[(tid * 131 + i) & 1023];
                let loaded = store.load(key, 4096).await.expect("load");
                black_box(loaded);
            }
        }));
    }
    for handle in handles {
        handle.await.expect("join");
    }
    let total_ops = threads * ops_per_thread;
    let secs = started.elapsed().as_secs_f64();
    println!(
        "MEMORY_SESSION_CONCURRENT threads={threads} ops={total_ops} total_ms={:.3} ops_per_sec={:.0}",
        secs * 1_000.0,
        total_ops as f64 / secs
    );
}
