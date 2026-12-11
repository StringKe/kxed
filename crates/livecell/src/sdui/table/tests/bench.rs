use crate::sdui::table::{MemoryRecords, RecordSource, TableQuery};
use serde_json::json;
use std::hint::black_box;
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
