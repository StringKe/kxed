//! 控制进程侧的短时复测入口：`KXED_TASK_BENCH_NODES` 只跑指定的进程数，`KXED_TASK_BENCH_REPS` 改每档轮数。

pub const DEFAULT_NODES: [usize; 5] = [1, 2, 4, 8, 10];
pub const DEFAULT_REPETITIONS: usize = 3;
const MAX_NODES: usize = 32;
const MAX_REPETITIONS: usize = 100;

/// 未设置时返回 `None`，沿用默认档位。多个值必须含 1，作为扩容倍率的基线。
pub fn nodes() -> Result<Option<Vec<usize>>, String> {
    read("KXED_TASK_BENCH_NODES").and_then(|raw| raw.map(|raw| parse_nodes(&raw)).transpose())
}

pub fn repetitions() -> Result<Option<usize>, String> {
    read("KXED_TASK_BENCH_REPS").and_then(|raw| raw.map(|raw| parse_repetitions(&raw)).transpose())
}

fn read(name: &str) -> Result<Option<String>, String> {
    match std::env::var(name) {
        Ok(value) => Ok(Some(value)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(_) => Err(format!("invalid {name}")),
    }
}

fn parse_nodes(raw: &str) -> Result<Vec<usize>, String> {
    let rule = || {
        format!("KXED_TASK_BENCH_NODES must be distinct values in 1..={MAX_NODES} separated by commas, including 1 when more than one is given")
    };
    let mut nodes = raw
        .split(',')
        .map(|value| {
            value
                .trim()
                .parse::<usize>()
                .ok()
                .filter(|value| (1..=MAX_NODES).contains(value))
        })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(rule)?;
    nodes.sort_unstable();
    let distinct = nodes.windows(2).all(|pair| pair[0] != pair[1]);
    if nodes.is_empty() || !distinct || (nodes.len() > 1 && nodes[0] != 1) {
        return Err(rule());
    }
    Ok(nodes)
}

fn parse_repetitions(raw: &str) -> Result<usize, String> {
    raw.trim()
        .parse::<usize>()
        .ok()
        .filter(|value| (1..=MAX_REPETITIONS).contains(value))
        .ok_or_else(|| format!("KXED_TASK_BENCH_REPS must be 1..={MAX_REPETITIONS}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_lists_are_sorted_and_keep_one_as_the_baseline() {
        assert_eq!(parse_nodes("4"), Ok(vec![4]));
        assert_eq!(parse_nodes("4, 1,10"), Ok(vec![1, 4, 10]));
        for invalid in ["", " ", "0", "1,1", "2,4", "1,x", "1,33", "1,,4"] {
            assert!(parse_nodes(invalid).is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn repetitions_reject_empty_zero_and_oversized_values() {
        assert_eq!(parse_repetitions("1"), Ok(1));
        for invalid in ["", "0", "101", "-1"] {
            assert!(parse_repetitions(invalid).is_err(), "{invalid:?}");
        }
    }
}
