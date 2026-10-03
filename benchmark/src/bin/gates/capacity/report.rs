use super::{LEVELS, TRIALS};
use kxed_bench::baseline::Metric;

const HIGH_TIER_FLOOR_PERCENT: u64 = 90;

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct WorkerResult {
    pub pid: u32,
    pub tell: u64,
    pub ask: u64,
    pub cpu: u64,
    pub http: u64,
}

#[derive(Debug)]
pub(super) struct Trial {
    pub workers: Vec<WorkerResult>,
}

impl Trial {
    fn aggregate(&self) -> WorkerResult {
        self.workers
            .iter()
            .copied()
            .fold(WorkerResult::default(), |mut total, worker| {
                total.tell = total.tell.saturating_add(worker.tell);
                total.ask = total.ask.saturating_add(worker.ask);
                total.cpu = total.cpu.saturating_add(worker.cpu);
                total.http = total.http.saturating_add(worker.http);
                total
            })
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Measurement {
    pub processes: usize,
    pub trials: usize,
    pub tell: u64,
    pub ask: u64,
    pub cpu: u64,
    pub http: u64,
    pub min_worker_tell: u64,
    pub min_worker_ask: u64,
    pub min_worker_cpu: u64,
    pub min_worker_http: u64,
}

impl Measurement {
    pub(super) fn from_trials(processes: usize, trials: &[Trial]) -> Result<Self, String> {
        if trials.len() != TRIALS {
            return Err(format!(
                "N={processes} produced {} trials, expected {TRIALS}",
                trials.len()
            ));
        }
        if trials.iter().any(|trial| trial.workers.len() != processes) {
            return Err(format!("N={processes} produced an incomplete worker set"));
        }
        let aggregates: Vec<_> = trials.iter().map(Trial::aggregate).collect();
        Ok(Self {
            processes,
            trials: trials.len(),
            tell: median(aggregates.iter().map(|result| result.tell)),
            ask: median(aggregates.iter().map(|result| result.ask)),
            cpu: median(aggregates.iter().map(|result| result.cpu)),
            http: median(aggregates.iter().map(|result| result.http)),
            min_worker_tell: worker_min(trials, |worker| worker.tell),
            min_worker_ask: worker_min(trials, |worker| worker.ask),
            min_worker_cpu: worker_min(trials, |worker| worker.cpu),
            min_worker_http: worker_min(trials, |worker| worker.http),
        })
    }
}

pub(crate) fn print(measurements: &[Measurement]) {
    let Some(baseline) = measurements.first() else {
        return;
    };
    for row in measurements {
        println!(
            "CAP N={} trials={} workers={} http={} http_ratio={:.3} tell={} tell_ratio={:.3} cpu={} cpu_ratio={:.3} ask={} ask_ratio={:.3} min_worker_http={} min_worker_tell={} min_worker_cpu={} min_worker_ask={}",
            row.processes,
            row.trials,
            row.processes,
            row.http,
            ratio(row.http, baseline.http),
            row.tell,
            ratio(row.tell, baseline.tell),
            row.cpu,
            ratio(row.cpu, baseline.cpu),
            row.ask,
            ratio(row.ask, baseline.ask),
            row.min_worker_http,
            row.min_worker_tell,
            row.min_worker_cpu,
            row.min_worker_ask,
        );
    }
    println!(
        "CAPACITY CONTRACT N2 HTTP/tell/CPU>=N1; N4/N8/N10 tell/CPU>=0.90*N1; ask=INFO-only; trials={TRIALS} median"
    );
}

/// 每档的中位聚合吞吐；固定下限只比 N=1，基线比较让 N=1 自身的回退也能被发现。
pub(crate) fn metrics(measurements: &[Measurement]) -> Vec<Metric> {
    measurements
        .iter()
        .flat_map(|row| {
            let n = row.processes;
            [
                Metric::higher(format!("C N{n} tell"), "ops/s", row.tell as f64),
                Metric::higher(format!("C N{n} cpu"), "ops/s", row.cpu as f64),
                Metric::higher(format!("C N{n} http"), "requests/s", row.http as f64),
                Metric::higher(format!("C N{n} ask"), "ops/s", row.ask as f64),
            ]
        })
        .collect()
}

pub(crate) fn failures(measurements: &[Measurement]) -> Vec<String> {
    let mut failures = Vec::new();
    if measurements.len() != LEVELS.len()
        || measurements
            .iter()
            .zip(LEVELS)
            .any(|(row, expected)| row.processes != expected)
    {
        failures.push("capacity sweep did not contain N=1/2/4/8/10 in order".into());
        return failures;
    }
    let baseline = measurements[0];
    for row in measurements {
        require_workers(*row, &mut failures);
        if row.processes == 2 {
            for (value, base, name) in [
                (row.http, baseline.http, "HTTP"),
                (row.tell, baseline.tell, "tell"),
                (row.cpu, baseline.cpu, "CPU"),
            ] {
                if value < base {
                    failures.push(format!("N2 {name} {value} < N1 {base}"));
                }
            }
        } else if row.processes > 2 {
            require_high_tier(*row, baseline, &mut failures);
        }
    }
    failures
}

fn require_workers(row: Measurement, failures: &mut Vec<String>) {
    for (value, name) in [
        (row.min_worker_http, "unmarked HTTP requests"),
        (row.min_worker_tell, "local tell acceptance"),
        (row.min_worker_cpu, "independent CPU work"),
        (row.min_worker_ask, "completed local asks"),
    ] {
        if value == 0 {
            failures.push(format!("N={} had a worker with zero {name}", row.processes));
        }
    }
}

fn require_high_tier(row: Measurement, baseline: Measurement, failures: &mut Vec<String>) {
    for (value, base, name) in [
        (row.tell, baseline.tell, "tell"),
        (row.cpu, baseline.cpu, "cpu"),
    ] {
        if below_percent(value, base, HIGH_TIER_FLOOR_PERCENT) {
            failures.push(format!(
                "N{} {name} {value} < {}% of N1 {base}",
                row.processes, HIGH_TIER_FLOOR_PERCENT
            ));
        }
    }
}

fn worker_min(trials: &[Trial], read: impl Fn(&WorkerResult) -> u64) -> u64 {
    trials
        .iter()
        .flat_map(|trial| trial.workers.iter().map(&read))
        .min()
        .unwrap_or(0)
}

pub(super) fn median(values: impl IntoIterator<Item = u64>) -> u64 {
    let mut values: Vec<_> = values.into_iter().collect();
    values.sort_unstable();
    values.get(values.len() / 2).copied().unwrap_or(0)
}

fn ratio(value: u64, baseline: u64) -> f64 {
    if baseline == 0 {
        0.0
    } else {
        value as f64 / baseline as f64
    }
}

fn below_percent(value: u64, baseline: u64, percent: u64) -> bool {
    (value as u128) * 100 < (baseline as u128) * (percent as u128)
}
