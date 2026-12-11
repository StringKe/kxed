use crate::{Assets, Html, HtmlDiv, ToHtml};
use std::hint::black_box;
use std::time::Instant;

#[test]
#[ignore = "manual release microbenchmark for Assets::extend and container rendering"]
fn bench_assets_and_html_container_hotpaths() {
    let base_assets = Assets::livecell();
    let table_style = crate::style!(file: "assets/tables.css");
    let extra_style = crate::style!(file: "assets/table-view.css");
    let row_html_empty_assets = Html::dangerously_from_raw(
        "<tr><td>1001</td><td>Alice</td><td>active</td><td>2026-12-11</td></tr>",
    );
    let row_html_with_style = Html::dangerously_from_raw(
        "<tr><td>1002</td><td>Bob</td><td>active</td><td>2026-12-11</td></tr>",
    )
    .style(table_style);

    // Scenario A: Container with 500 children where first child carries livecell assets and rest have empty/duplicate assets
    let iters = 200usize;
    let started = Instant::now();
    for _ in 0..iters {
        let mut div = HtmlDiv::new().class("table-body");
        div = div.child(Html::dangerously_from_raw("<div>header</div>").with_assets(&base_assets));
        for i in 0..500 {
            if i % 10 == 0 {
                div = div.child(row_html_with_style.clone());
            } else {
                div = div.child(row_html_empty_assets.clone());
            }
        }
        let html = div.to_html();
        black_box(html);
    }
    let ms = started.elapsed().as_secs_f64() * 1_000.0;
    println!(
        "HTML_CONTAINER_500_CHILDREN iters={iters} total_ms={ms:.3} per_op_us={:.2} ops_sec={:.0}",
        ms * 1_000.0 / iters as f64,
        iters as f64 / (ms / 1_000.0)
    );

    // Scenario B: Html::fragment with 500 children (carrying styles)
    let started = Instant::now();
    for _ in 0..iters {
        let mut children = Vec::with_capacity(501);
        children.push(Html::dangerously_from_raw("<div>header</div>").with_assets(&base_assets));
        for i in 0..500 {
            if i % 10 == 0 {
                children.push(row_html_with_style.clone());
            } else {
                children.push(row_html_empty_assets.clone());
            }
        }
        let html = Html::fragment(black_box(children));
        black_box(html);
    }
    let ms = started.elapsed().as_secs_f64() * 1_000.0;
    println!(
        "HTML_FRAGMENT_500_CHILDREN iters={iters} total_ms={ms:.3} per_op_us={:.2} ops_sec={:.0}",
        ms * 1_000.0 / iters as f64,
        iters as f64 / (ms / 1_000.0)
    );

    // Scenario C: Pure Assets::extend loop (500 merges into livecell base)
    let empty_assets = Assets::default();
    let single_extra = Assets::default().styles([extra_style]);
    let iters_ext = 500usize;
    let started = Instant::now();
    for _ in 0..iters_ext {
        let mut acc = base_assets.clone();
        for i in 0..500 {
            if i % 50 == 0 {
                acc.extend(black_box(&single_extra));
            } else {
                acc.extend(black_box(&empty_assets));
            }
        }
        black_box(acc);
    }
    let ms = started.elapsed().as_secs_f64() * 1_000.0;
    println!(
        "ASSETS_EXTEND_500X iters={iters_ext} total_ms={ms:.3} per_op_us={:.2} ops_sec={:.0}",
        ms * 1_000.0 / iters_ext as f64,
        iters_ext as f64 / (ms / 1_000.0)
    );
}
