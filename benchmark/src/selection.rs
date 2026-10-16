//! 控制进程侧的短时复测入口：`<前缀>_NODES` 只跑指定的进程数，`<前缀>_REPS` 改每档轮数。

pub const DEFAULT_NODES: [usize; 5] = [1, 2, 4, 8, 10];
pub const DEFAULT_REPETITIONS: usize = 3;
const MAX_NODES: usize = 32;
const MAX_REPETITIONS: usize = 100;

/// 一个编排器的选择变量；`baseline` 要求多个进程数里含 1，作为扩容倍率的基线。
pub struct Selection {
    pub nodes: &'static str,
    pub repetitions: &'static str,
    pub baseline: bool,
}

pub const TASK: Selection = Selection {
    nodes: "KXED_BENCH_TASK_NODES",
    repetitions: "KXED_BENCH_TASK_REPS",
    baseline: true,
};

/// Event 矩阵只报各档的回调速率，不算扩容倍率，配对对照可以只跑 N≥2 的档位。
pub const EVENT: Selection = Selection {
    nodes: "KXED_BENCH_EVENT_NODES",
    repetitions: "KXED_BENCH_EVENT_REPS",
    baseline: false,
};

impl Selection {
    /// 未设置时返回 `None`，沿用默认档位。
    pub fn nodes(&self) -> Result<Option<Vec<usize>>, String> {
        read(self.nodes).and_then(|raw| raw.map(|raw| self.parse_nodes(&raw)).transpose())
    }

    pub fn repetitions(&self) -> Result<Option<usize>, String> {
        read(self.repetitions)
            .and_then(|raw| raw.map(|raw| self.parse_repetitions(&raw)).transpose())
    }

    fn parse_nodes(&self, raw: &str) -> Result<Vec<usize>, String> {
        let rule = || {
            let baseline = if self.baseline {
                ", including 1 when more than one is given"
            } else {
                ""
            };
            format!(
                "{} must be distinct values in 1..={MAX_NODES} separated by commas{baseline}",
                self.nodes
            )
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
        let missing_baseline = self.baseline && nodes.len() > 1 && nodes[0] != 1;
        if nodes.is_empty() || !distinct || missing_baseline {
            return Err(rule());
        }
        Ok(nodes)
    }

    fn parse_repetitions(&self, raw: &str) -> Result<usize, String> {
        raw.trim()
            .parse::<usize>()
            .ok()
            .filter(|value| (1..=MAX_REPETITIONS).contains(value))
            .ok_or_else(|| format!("{} must be 1..={MAX_REPETITIONS}", self.repetitions))
    }
}

fn read(name: &str) -> Result<Option<String>, String> {
    match std::env::var(name) {
        Ok(value) => Ok(Some(value)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(_) => Err(format!("invalid {name}")),
    }
}

/// 轮数为偶数时取较低的中位数，与 3 轮取第 2 个一致。
pub fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[(values.len() - 1) / 2]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_node_lists_are_sorted_and_keep_one_as_the_baseline() {
        assert_eq!(TASK.parse_nodes("4"), Ok(vec![4]));
        assert_eq!(TASK.parse_nodes("4, 1,10"), Ok(vec![1, 4, 10]));
        for invalid in ["", " ", "0", "1,1", "2,4", "1,x", "1,33", "1,,4"] {
            assert!(TASK.parse_nodes(invalid).is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn event_node_lists_need_no_baseline() {
        assert_eq!(EVENT.parse_nodes("10, 2,8"), Ok(vec![2, 8, 10]));
        for invalid in ["", "0", "2,2", "1,33"] {
            assert!(EVENT.parse_nodes(invalid).is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn repetitions_reject_empty_zero_and_oversized_values() {
        assert_eq!(TASK.parse_repetitions("1"), Ok(1));
        for invalid in ["", "0", "101", "-1"] {
            assert!(EVENT.parse_repetitions(invalid).is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn the_median_of_an_even_count_is_the_lower_middle() {
        assert_eq!(median(vec![3.0, 1.0, 2.0]), 2.0);
        assert_eq!(median(vec![4.0, 1.0, 3.0, 2.0]), 2.0);
        assert_eq!(median(vec![5.0]), 5.0);
    }
}
