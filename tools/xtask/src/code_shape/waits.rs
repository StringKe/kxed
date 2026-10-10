use std::ffi::OsStr;
use std::path::{Component, Path};

/// 打包门禁的 consumer fixture 只依赖公开 facade，不属于仓库测试套件。
const FIXTURES: &str = "tests/repo/fixtures/";
/// 守卫自身的用例以字面量等待为样本。
const OWN_TESTS: &str = "tools/xtask/src/code_shape/tests.rs";
const PREFIXES: &[&str] = &["std::time::", "tokio::time::"];

/// 测试里秒级字面量的轮询期限或 `timeout` 上限会在负载下假失败；等待事件用 EVENT_LIMIT，刻意的窗口提成具名 const。
pub fn failures(path: &Path, lines: &[&str]) -> Vec<String> {
    if path.extension().and_then(|value| value.to_str()) != Some("rs")
        || path.starts_with(FIXTURES)
        || path == Path::new(OWN_TESTS)
        || !test_file(path)
    {
        return Vec::new();
    }
    lines
        .iter()
        .enumerate()
        .filter(|(index, line)| {
            polling_deadline(line)
                || literal_timeout(line, lines.get(index + 1).copied())
                || literal_upper_bound(line)
        })
        .map(|(index, _)| {
            format!(
                "{}:{}: waits under a literal duration; use kxed_core::testing::EVENT_LIMIT (or STORAGE_SETTLE), geometric_midpoint for an upper bound, or a named const for a deliberate window",
                path.display(),
                index + 1
            )
        })
        .collect()
}

/// 内联 `#[cfg(test)] mod tests` 不在范围内：按文件判定无法区分它与同文件的运行时代码。
fn test_file(path: &Path) -> bool {
    path.components()
        .any(|component| component == Component::Normal(OsStr::new("tests")))
        || path
            .file_stem()
            .and_then(OsStr::to_str)
            .is_some_and(|stem| stem == "tests" || stem.ends_with("_tests"))
}

fn polling_deadline(line: &str) -> bool {
    if !line.trim_start().starts_with("let ") {
        return false;
    }
    let Some(start) = line.find("Instant::now() + ") else {
        return false;
    };
    literal_duration(&line[start + "Instant::now() + ".len()..])
}

/// `while` 条件是循环窗口不是断言；断言里的耗时上界要写成两个期限的几何中点或具名常量。
fn literal_upper_bound(line: &str) -> bool {
    !line.trim_start().starts_with("while ")
        && ["elapsed() < ", "elapsed() <= "].iter().any(|operator| {
            line.match_indices(operator)
                .any(|(start, _)| literal_duration(&line[start + operator.len()..]))
        })
}

/// 裸 `timeout(` 与通道的 `.recv_timeout(` 都是等待事件的上限；第一个实参换到下一行时一并读取。
fn literal_timeout(line: &str, next: Option<&str>) -> bool {
    line.match_indices("timeout(").any(|(start, matched)| {
        let prefix = &line[..start];
        let bare = prefix.ends_with(".recv_")
            || prefix.chars().next_back().is_none_or(|before| {
                !(before.is_ascii_alphanumeric() || before == '_' || before == '.')
            });
        let argument = match line[start + matched.len()..].trim() {
            "" => next.map(str::trim_start).unwrap_or_default(),
            argument => argument,
        };
        bare && literal_duration(argument)
    })
}

fn literal_duration(text: &str) -> bool {
    let text = PREFIXES
        .iter()
        .find_map(|prefix| text.strip_prefix(prefix))
        .unwrap_or(text);
    let (minimum, digits) = if let Some(digits) = text.strip_prefix("Duration::from_secs(") {
        (0, digits)
    } else if let Some(digits) = text.strip_prefix("Duration::from_millis(") {
        (1_000, digits)
    } else {
        return false;
    };
    let Some(end) = digits.find(')') else {
        return false;
    };
    digits[..end]
        .replace('_', "")
        .parse::<u64>()
        .is_ok_and(|amount| amount >= minimum)
}
