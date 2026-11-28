use anyhow::{bail, Context, Result};

/// 一次 cachegrind 运行的全进程计数。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Counts {
    pub ir: f64,
    pub i1_misses: f64,
}

/// 从 valgrind 的 stderr 摘要取 `I refs` 与 `I1 misses`；行首带 `==pid==` 前缀，数字带千分位逗号。
pub(super) fn summary(stderr: &str) -> Result<Counts> {
    Ok(Counts {
        ir: field(stderr, "I   refs:")?,
        i1_misses: field(stderr, "I1  misses:")?,
    })
}

fn field(stderr: &str, label: &str) -> Result<f64> {
    let line = stderr
        .lines()
        .find_map(|line| line.split_once(label).map(|(_, value)| value))
        .with_context(|| format!("cachegrind summary has no `{label}` line"))?;
    let digits: String = line.chars().filter(char::is_ascii_digit).collect();
    match digits.parse::<f64>() {
        Ok(value) => Ok(value),
        Err(_) => bail!("cachegrind `{label}` line has no number: {line}"),
    }
}

/// 测量窗口内完成与出错的请求数。
pub(super) struct Window {
    pub accepted: u64,
    pub errors: u64,
}

/// worker 在 stdout 最后一行打印 `Sample` JSON。
pub(super) fn window(stdout: &str) -> Result<Window> {
    let line = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with('{'))
        .context("the worker printed no Sample JSON")?;
    let sample: serde_json::Value = serde_json::from_str(line).context("Sample JSON")?;
    let count = |name: &str| {
        sample[name]
            .as_u64()
            .with_context(|| format!("Sample has no `{name}`"))
    };
    Ok(Window {
        accepted: count("accepted")?,
        errors: count("errors")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const STDERR: &str = "==9== I   refs:      1,234,567\n==9== I1  misses:        12,345\n==9== LLi misses:        1,000\n";

    #[test]
    fn summary_reads_instruction_counts_with_thousands_separators() {
        let counts = summary(STDERR).unwrap();
        assert_eq!(counts.ir, 1_234_567.0);
        assert_eq!(counts.i1_misses, 12_345.0);
    }

    #[test]
    fn summary_without_cache_simulation_is_an_error() {
        assert!(summary("==9== I   refs:      5\n").is_err());
    }

    #[test]
    fn window_reads_the_last_json_line() {
        let stdout = "noise\n{\"accepted\":42,\"errors\":1}\n";
        let window = window(stdout).unwrap();
        assert_eq!((window.accepted, window.errors), (42, 1));
        assert!(super::window("nothing\n").is_err());
    }
}
