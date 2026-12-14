use crate::sdui::table::{
    MemoryRecords, RecordSource, TableCapabilities, TableGroup, TableQuery, TableSort, TableState,
};
use serde_json::json;
use std::hint::black_box;
use std::sync::Arc;
use std::time::Instant;

#[tokio::test]
#[ignore = "manual release microbenchmark for MemoryRecords tree pagination and search"]
async fn bench_memory_records_tree_hotpaths() {
    // 3,000 rows: 1,000 roots + 2,000 children
    let mut rows = Vec::with_capacity(3_000);
    for i in 0..1_000 {
        rows.push(json!({
            "id": format!("root-{i}"),
            "parent_id": "",
            "name": format!("Department Node {i}"),
            "status": if i % 2 == 0 { "active" } else { "archived" },
        }));
    }
    for i in 0..2_000 {
        rows.push(json!({
            "id": format!("child-{i}"),
            "parent_id": format!("root-{}", i % 800),
            "name": format!("Team Member {i}"),
            "status": "active",
        }));
    }
    let source = MemoryRecords::new(rows).searchable(["name", "status"]);

    let query_page = TableQuery::default()
        .with_tree("parent_id")
        .with_per_page(100);
    let first = source.load(&query_page).await.unwrap();
    assert_eq!(first.records().len(), 100);

    let iters = 50usize;
    let started = Instant::now();
    for _ in 0..iters {
        let out = source.load(black_box(&query_page)).await.unwrap();
        black_box(out);
    }
    let ms = started.elapsed().as_secs_f64() * 1_000.0;
    println!(
        "MEMORY_RECORDS_TREE_PAGE_100 iters={iters} total_ms={ms:.3} per_op_us={:.2} ops_sec={:.0}",
        ms * 1_000.0 / iters as f64,
        iters as f64 / (ms / 1_000.0)
    );

    let query_search = TableQuery::default()
        .with_tree("parent_id")
        .with_search("Department Node")
        .with_per_page(100);
    let started = Instant::now();
    for _ in 0..iters {
        let out = source.load(black_box(&query_search)).await.unwrap();
        black_box(out);
    }
    let ms = started.elapsed().as_secs_f64() * 1_000.0;
    println!(
        "MEMORY_RECORDS_TREE_SEARCH_100 iters={iters} total_ms={ms:.3} per_op_us={:.2} ops_sec={:.0}",
        ms * 1_000.0 / iters as f64,
        iters as f64 / (ms / 1_000.0)
    );
}

#[tokio::test]
#[ignore = "manual release microbenchmark for 10k MemoryRecords sorting and header sort URL rendering"]
async fn bench_table_sorting_and_header_urls() {
    let rows: Vec<_> = (0..10_000_u64)
        .map(|i| {
            json!({
                "id": i,
                "name": format!("Order {:05}", (i * 7_919) % 10_000),
                "team": format!("team-{}", i % 12),
                "score": (i * 1_047) % 1_000,
                "created_at": format!("2026-01-{:02}T{:02}:{:02}:{:02}Z", (i % 28) + 1, (i / 3600) % 24, (i / 60) % 60, i % 60),
            })
        })
        .collect();
    let source = MemoryRecords::new(rows);
    let iters = 30usize;

    for (label, query) in [
        (
            "SINGLE_DESC_10K_TOP25",
            TableQuery::new()
                .with_sort(TableSort::descending("created_at"))
                .with_per_page(25),
        ),
        (
            "MULTI_SORT_10K_TOP25",
            TableQuery::new()
                .with_sorts([
                    TableSort::descending("created_at"),
                    TableSort::ascending("name"),
                ])
                .with_per_page(25),
        ),
        (
            "GROUPED_SORT_10K",
            TableQuery::new()
                .with_group(TableGroup::ascending("team"))
                .with_sort(TableSort::descending("score"))
                .with_per_page(25),
        ),
    ] {
        let started = Instant::now();
        for _ in 0..iters {
            let page = source.load(black_box(&query)).await.unwrap();
            black_box(page);
        }
        let ms = started.elapsed().as_secs_f64() * 1_000.0;
        println!(
            "{label} iters={iters} total_ms={ms:.3} per_op_us={:.2}",
            ms * 1_000.0 / iters as f64
        );
    }

    let cols: Vec<String> = (0..12).map(|i| format!("col_{i}")).collect();
    let caps = TableCapabilities::new()
        .global_search()
        .sortable(cols.clone())
        .filters(["status", "region"]);
    let mut state = TableState::new("orders", Arc::new(MemoryRecords::new([])))
        .default_sort_desc("col_0")
        .declare(caps);
    state.read_location(
        "/orders",
        Some("tab=active&orders_search=abc&orders_f_status=open&orders_f_region=us&orders_page=2"),
    );

    let url_iters = 2_000usize;
    let started = Instant::now();
    for _ in 0..url_iters {
        let tpl = state.sort_url_template();
        for col in &cols {
            black_box(tpl.sort_url(state.query(), state.defaults(), col));
            black_box(tpl.multi_sort_url(state.query(), state.defaults(), col));
        }
    }
    let ms = started.elapsed().as_secs_f64() * 1_000.0;
    println!(
        "HEADER_SORT_URLS_12COLS iters={url_iters} total_ms={ms:.3} per_op_us={:.2}",
        ms * 1_000.0 / url_iters as f64
    );
}
