use crate::{AssetCollector, Assets, HtmlBuffer, PreEscaped, RenderSink, RenderSsr, ViewAsset};
use std::hint::black_box;
use std::time::Instant;

#[test]
#[ignore = "manual release microbenchmark for Assets::extend and container rendering"]
fn bench_assets_and_html_container_hotpaths() {
    let base_assets = Assets::livecell();
    let extra_style = crate::style!(file: "assets/table-view.css");
    let row_html_empty = "<tr><td>1001</td><td>Alice</td><td>active</td><td>2026-12-11</td></tr>";
    let row_html_with_style =
        "<tr><td>1002</td><td>Bob</td><td>active</td><td>2026-12-11</td></tr>";

    // Scenario A: Shared RenderSink with 500 children
    let iters = 200usize;
    let started = Instant::now();
    for _ in 0..iters {
        let mut buf = HtmlBuffer::with_capacity(4096);
        let mut assets = AssetCollector::new();
        let mut sink = RenderSink::new(&mut buf, &mut assets);
        sink.buf.push_static("<div class=\"table-body\">");
        PreEscaped("<div>header</div>").render_to(&mut sink);
        for i in 0..500 {
            if i % 10 == 0 {
                sink.push_asset(ViewAsset::StyleSheet {
                    href: "/_livecell/assets/tables.css".to_owned(),
                    integrity: None,
                });
                PreEscaped(row_html_with_style).render_to(&mut sink);
            } else {
                PreEscaped(row_html_empty).render_to(&mut sink);
            }
        }
        sink.buf.push_static("</div>");
        black_box((buf.into_string(), assets.finish()));
    }
    let ms = started.elapsed().as_secs_f64() * 1_000.0;
    println!(
        "HTML_CONTAINER_500_CHILDREN iters={iters} total_ms={ms:.3} per_op_us={:.2} ops_sec={:.0}",
        ms * 1_000.0 / iters as f64,
        iters as f64 / (ms / 1_000.0)
    );

    // Scenario B: Pure Assets::extend loop (500 merges into livecell base)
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
