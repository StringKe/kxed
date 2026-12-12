//! `kxed-view` 热路径微基准：编译期 `view!` SSR 零中间分配渲染、属性/文本转义与 `BlockArena` 双缓冲增量 Diff。

use kxed::view::block::DiffScratch;
use kxed::view::prelude::*;
use std::hint::black_box;
use std::time::Instant;

pub(crate) fn run() {
    bench_view_ssr_table();
    bench_view_block_diff();
}

struct BenchRow {
    id: u64,
    name: String,
    status: &'static str,
    amount: i64,
}

fn sample_rows(n: usize) -> Vec<BenchRow> {
    (1..=n as u64)
        .map(|id| BenchRow {
            id,
            name: if id % 7 == 0 {
                format!("Order <#{id}> & \"VIP\"")
            } else {
                format!("Order #{id}")
            },
            status: match id % 3 {
                0 => "paid",
                1 => "pending",
                _ => "shipped",
            },
            amount: (id as i64) * 199,
        })
        .collect()
}

fn bench_view_ssr_table() {
    let rows = sample_rows(500);
    let iters = 200usize;
    let mut buf = HtmlBuffer::with_capacity(64 * 1024);
    let mut assets = AssetCollector::new();
    let started = Instant::now();
    let mut bytes = 0usize;
    for _ in 0..iters {
        let rows = rows.as_slice();
        buf.clear();
        assets.clear();
        let mut sink = RenderSink::new(&mut buf, &mut assets);
        let rendered = view! {
            <section class="kxed-bench-table" data-rows={rows.len()}>
                <table>
                    <thead>
                        <tr>
                            <th>"ID"</th>
                            <th>"Order"</th>
                            <th>"Status"</th>
                            <th>"Amount"</th>
                        </tr>
                    </thead>
                    <tbody>
                        @for row in rows.iter() key=row.id {
                            <tr data-id={row.id} data-status={row.status}>
                                <td>{row.id}</td>
                                <td>{row.name.as_str()}</td>
                                <td>{row.status}</td>
                                <td>{row.amount}</td>
                            </tr>
                        }
                    </tbody>
                </table>
            </section>
        };
        rendered.render_to(&mut sink);
        bytes = buf.as_str().len();
        black_box(buf.as_str());
    }
    let ms = started.elapsed().as_secs_f64() * 1_000.0;
    println!(
        "KXED_BENCH_VIEW_SSR_TABLE rows={} bytes={bytes} iters={iters} total_ms={ms:.3} per_op_us={:.3}",
        rows.len(),
        ms * 1_000.0 / iters as f64
    );
}

fn bench_view_block_diff() {
    let mut old_snap = view! {
        <article class="card" data-status="pending">
            <h2>"Order #1024"</h2>
            <p class="summary">"Items: 3"</p>
            <button type="button" disabled={false}>"Approve"</button>
        </article>
    }
    .snapshot();
    let new_snap = view! {
        <article class="card" data-status="approved">
            <h2>"Order #1024"</h2>
            <p class="summary">"Items: 4"</p>
            <button type="button" disabled={true}>"Approved"</button>
        </article>
    }
    .snapshot();

    let iters = 10_000usize;
    let mut scratch = DiffScratch::default();
    let started = Instant::now();
    let mut ops_len = 0usize;
    for i in 0..iters {
        let (a, b) = if i % 2 == 0 {
            (&old_snap, &new_snap)
        } else {
            (&new_snap, &old_snap)
        };
        let ops = diff_blocks(a, b, &mut scratch);
        ops_len = ops.len();
        black_box(ops);
    }
    let ms = started.elapsed().as_secs_f64() * 1_000.0;
    old_snap.slots.clear();
    black_box(old_snap);
    println!(
        "KXED_BENCH_VIEW_BLOCK_DIFF ops={ops_len} iters={iters} total_ms={ms:.3} per_op_us={:.3}",
        ms * 1_000.0 / iters as f64
    );
}
