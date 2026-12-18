use super::messages::median;
use kxed::plugins::livecell::sdui::{BadgeColumn, Color, TextEntry};
use std::hint::black_box;
use std::time::Instant;

pub(super) fn run() {
    for (size, distinct) in [(1, 1), (4, 4), (128, 128), (8192, 8), (8192, 8192)] {
        let states: Vec<_> = (0..size)
            .map(|i| {
                let (label, color) = if i % 3 == 0 {
                    ("已发货", Color::Success)
                } else {
                    ("已退回", Color::Danger)
                };
                (format!("status-{:05}", i % distinct), label, color)
            })
            .collect();
        let iterations = (4096_u128 / size).max(1);
        let ns = median(|| {
            let start = Instant::now();
            for _ in 0..iterations {
                let source = black_box(&states).iter().cloned();
                black_box(BadgeColumn::make("status").states(source.clone()));
                black_box(TextEntry::make("status").states(source));
            }
            start.elapsed().as_nanos() / iterations
        });
        println!("STATE_MAP_{distinct} n={size} per_pair_ns={ns}");
    }
}
