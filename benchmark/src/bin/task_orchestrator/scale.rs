use kxed_bench::baseline::Metric;

pub struct Summary {
    pub normal: f64,
    pub map_reduce: f64,
    pub normal_sustained: f64,
    pub map_reduce_sustained: f64,
}

impl Summary {
    pub fn metrics(&self, nodes: usize) -> Vec<Metric> {
        vec![
            Metric::higher(format!("D N{nodes} normal"), "tasks/s", self.normal),
            Metric::higher(
                format!("D N{nodes} map_reduce"),
                "partitions/s",
                self.map_reduce,
            ),
            Metric::higher(
                format!("D N{nodes} normal_sustained"),
                "tasks/s",
                self.normal_sustained,
            ),
            Metric::higher(
                format!("D N{nodes} map_reduce_sustained"),
                "partitions/s",
                self.map_reduce_sustained,
            ),
        ]
    }
}

#[derive(Default)]
pub struct Rates {
    normal: Vec<f64>,
    map_reduce: Vec<f64>,
    normal_sustained: Vec<f64>,
    map_reduce_sustained: Vec<f64>,
}

impl Rates {
    pub fn push(&mut self, mode: &str, rate: f64) {
        match mode {
            "normal" => self.normal.push(rate),
            "map_reduce" => self.map_reduce.push(rate),
            "normal_sustained" => self.normal_sustained.push(rate),
            _ => self.map_reduce_sustained.push(rate),
        }
    }
}

pub fn summarize(nodes: usize, rates: &mut Rates, baseline: Option<&Summary>) -> Summary {
    let summary = Summary {
        normal: median(&mut rates.normal),
        map_reduce: median(&mut rates.map_reduce),
        normal_sustained: median(&mut rates.normal_sustained),
        map_reduce_sustained: median(&mut rates.map_reduce_sustained),
    };
    let reference = baseline.unwrap_or(&summary);
    println!(
        "TASK_SCALE {}",
        kxed::serde_json::json!({
            "n": nodes,
            "baseline_nodes": if baseline.is_some() { 1 } else { nodes },
            "normal_median_per_second": summary.normal,
            "map_reduce_median_partitions_per_second": summary.map_reduce,
            "normal_speedup": summary.normal / reference.normal,
            "map_reduce_speedup": summary.map_reduce / reference.map_reduce,
            "normal_sustained_median_per_second": summary.normal_sustained,
            "map_reduce_sustained_median_partitions_per_second": summary.map_reduce_sustained,
            "normal_sustained_speedup": summary.normal_sustained / reference.normal_sustained,
            "map_reduce_sustained_speedup": summary.map_reduce_sustained / reference.map_reduce_sustained,
        })
    );
    summary
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}
