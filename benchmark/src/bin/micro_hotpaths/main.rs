//! 可复现的热路径微基准：测量本地有序集合、进程内全文检索、SDUI 树形与内存并发争用在 release 下的真实耗时。

mod batch;
mod messages;
mod round2;
mod states;
mod view;

use kxed::app::AppCtxAccess as _;
use kxed::config::ConfigLoader;
use kxed::plugins::cache::{Cache, CachePlugin};
use kxed::plugins::search::{
    Filter, IndexSchema, IndexWriter, MemoryEngine, Scope, SearchEngine, SearchRequest, SortOrder,
};
use kxed::serde_json::json;
use kxed::App;
use std::hint::black_box;
use std::time::Instant;

fn main() {
    kxed_bench::require_release_build();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    runtime.block_on(run());
}

async fn run() {
    if std::env::args().any(|arg| arg == "--states") {
        states::run();
        return;
    }
    if std::env::args().any(|arg| arg == "--batch") {
        batch::run();
        return;
    }
    if std::env::args().any(|arg| arg == "--messages") {
        messages::run();
        return;
    }
    if std::env::args().any(|arg| arg == "--sorted") {
        bench_sorted_set().await;
        return;
    }
    if std::env::args().any(|arg| arg == "--view") {
        view::run();
        return;
    }
    if std::env::args().any(|arg| arg == "--round2") {
        round2::run().await;
        return;
    }
    messages::run();
    batch::run();
    bench_sorted_set().await;
    bench_memory_search().await;
    view::run();
    round2::run().await;
}

async fn bench_sorted_set() {
    let config = ConfigLoader::testing()
        .with_override("cache.max_capacity_bytes", 64 * 1024 * 1024_u64)
        .expect("override");
    let running = App::new()
        .config(config)
        .plugin(CachePlugin::new())
        .start()
        .await
        .expect("start cache");
    let cache = running.state::<Cache>().expect("cache state");
    let board = cache.sorted("leaderboard");

    let n = 5_000usize;
    let members: Vec<String> = (0..n).map(|i| format!("player:{i:05}")).collect();

    let started = Instant::now();
    for (i, member) in members.iter().enumerate() {
        board
            .add(member, ((i * 7919) % 100_000) as i64)
            .await
            .expect("add");
    }
    let add_ms = started.elapsed().as_secs_f64() * 1_000.0;
    println!(
        "SORTED_ADD n={n} total_ms={add_ms:.3} per_op_us={:.3}",
        add_ms * 1_000.0 / n as f64
    );

    let top_iters = 500usize;
    let started = Instant::now();
    for _ in 0..top_iters {
        let top = board.top(10).await.expect("top");
        black_box(top);
    }
    let top_ms = started.elapsed().as_secs_f64() * 1_000.0;
    println!(
        "SORTED_TOP10 n={n} iters={top_iters} total_ms={top_ms:.3} per_op_us={:.3}",
        top_ms * 1_000.0 / top_iters as f64
    );

    let rank_iters = 500usize;
    let mut expected = vec![0; n];
    let mut order: Vec<_> = (0..n).collect();
    order.sort_by_key(|i| std::cmp::Reverse(i * 7919 % 100_000));
    for (rank, &index) in order.iter().enumerate() {
        expected[index] = rank;
    }
    let started = Instant::now();
    for i in 0..rank_iters {
        let rank = board.rank(&members[i % n]).await.expect("rank");
        assert_eq!(black_box(rank), Some(expected[i % n]));
    }
    let rank_ms = started.elapsed().as_secs_f64() * 1_000.0;
    println!(
        "SORTED_RANK n={n} iters={rank_iters} total_ms={rank_ms:.3} per_op_us={:.3}",
        rank_ms * 1_000.0 / rank_iters as f64
    );

    let incr_iters = 2_000usize;
    let started = Instant::now();
    for i in 0..incr_iters {
        let score = board.incr(&members[i % n], 3).await.expect("incr");
        black_box(score);
    }
    let incr_ms = started.elapsed().as_secs_f64() * 1_000.0;
    println!(
        "SORTED_INCR n={n} iters={incr_iters} total_ms={incr_ms:.3} per_op_us={:.3}",
        incr_ms * 1_000.0 / incr_iters as f64
    );

    let started = Instant::now();
    for i in 0..rank_iters {
        let member = &members[i % n];
        board.incr(member, 1).await.expect("incr");
        black_box(board.rank(member).await.expect("rank").expect("member"));
    }
    let elapsed = started.elapsed().as_secs_f64() * 1_000.0;
    println!(
        "SORTED_INCR_RANK n={n} iters={rank_iters} total_ms={elapsed:.3} per_pair_us={:.3}",
        elapsed * 1_000.0 / rank_iters as f64
    );

    running.shutdown().await.expect("shutdown");
}

async fn bench_memory_search() {
    let engine = MemoryEngine::new();
    let schema = IndexSchema::new("articles", "articles", "id")
        .searchable(["title", "body"])
        .filterable(["status", "category"])
        .sortable(["views"]);
    engine.ensure_index(&schema).await.expect("ensure_index");

    let n = 10_000usize;
    for i in 0..n {
        let rare = if i % 500 == 0 { "quantum" } else { "general" };
        let topic = if i % 25 == 0 { "rust" } else { "backend" };
        let status = if i % 3 == 0 { "published" } else { "draft" };
        let doc = json!({
            "title": format!("Article {i} about {topic} systems and {rare} design"),
            "body": format!("Detailed guide number {i} covering distributed consensus, caching, and {topic} performance tuning."),
            "status": status,
            "category": (i % 10) as i64,
            "views": ((i * 104_729) % 50_000) as i64,
        });
        engine
            .upsert("articles", &i.to_string(), 1, doc)
            .await
            .expect("upsert");
    }

    let queries: [(&str, SearchRequest, usize); 4] = [
        (
            "SEARCH_RARE",
            SearchRequest::new(Scope::global())
                .text("quantum")
                .page(0, 10),
            200,
        ),
        (
            "SEARCH_AND",
            SearchRequest::new(Scope::global())
                .text("rust quantum")
                .page(0, 10),
            200,
        ),
        (
            "SEARCH_MISS",
            SearchRequest::new(Scope::global())
                .text("nonexistentterm")
                .page(0, 10),
            200,
        ),
        (
            "SEARCH_FILTER_SORT",
            SearchRequest::new(Scope::global())
                .text("rust")
                .filter(Filter::eq("status", "published"))
                .sort("views", SortOrder::Desc)
                .page(0, 10),
            100,
        ),
    ];

    for (label, req, iters) in queries {
        let started = Instant::now();
        for _ in 0..iters {
            let hits = engine.search(&schema, &req).await.expect("search");
            black_box(hits);
        }
        let ms = started.elapsed().as_secs_f64() * 1_000.0;
        println!(
            "{label} docs={n} iters={iters} total_ms={ms:.3} per_op_us={:.3}",
            ms * 1_000.0 / iters as f64
        );
    }
}
