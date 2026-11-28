/// ASan 加 debug assertions 下本机 M 系列每秒数千次；低于此值说明 target 卡在慢路径，结果不能算覆盖。
pub(super) const MIN_EXECS_PER_SECOND: u64 = 200;

#[derive(Debug, Default, PartialEq)]
pub(super) struct Stats {
    pub executed: Option<u64>,
    pub cov: Option<u64>,
    pub corpus: Option<u64>,
}

impl Stats {
    /// `stat::` 行来自 `-print_final_stats=1`；cov 与 corp 取最后一条状态行，只用于汇报。
    pub(super) fn parse(log: &str) -> Self {
        let mut stats = Self::default();
        for line in log.lines() {
            if let Some(value) = line.strip_prefix("stat::number_of_executed_units:") {
                stats.executed = value.trim().parse().ok();
            }
            if line.starts_with('#') && line.contains(" cov: ") {
                stats.cov = field(line, "cov:");
                stats.corpus = field(line, "corp:");
            }
        }
        stats
    }
}

fn field(line: &str, key: &str) -> Option<u64> {
    let mut words = line.split_whitespace();
    words.find(|word| *word == key)?;
    words.next()?.split('/').next()?.parse().ok()
}

pub(super) fn show(value: Option<u64>) -> String {
    value.map_or_else(|| "?".to_string(), |value| value.to_string())
}

pub(super) fn verdict(
    success: bool,
    found: &[String],
    stats: &Stats,
    seconds: u64,
) -> Result<(), String> {
    if !found.is_empty() {
        return Err(format!("libFuzzer saved {}", found.join(", ")));
    }
    if !success {
        return Err("libFuzzer exited with failure".to_string());
    }
    let executed = stats.executed.ok_or("libFuzzer printed no final stats")?;
    let floor = MIN_EXECS_PER_SECOND * seconds;
    if executed < floor {
        return Err(format!(
            "executed {executed} inputs, below the floor of {floor} ({MIN_EXECS_PER_SECOND}/s)"
        ));
    }
    Ok(())
}
