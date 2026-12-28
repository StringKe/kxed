use std::ffi::OsStr;
use std::path::{Component, Path};

/// 打包门禁的 consumer fixture 只依赖公开 facade，不属于仓库测试套件。
const FIXTURES: &str = "tests/repo/fixtures/";
/// 守卫自身的用例以字面量等待为样本。
const OWN_TESTS: &[&str] = &[
    "tools/xtask/src/code_shape/tests.rs",
    "tools/xtask/src/code_shape/waits_tests.rs",
];
const PREFIXES: &[&str] = &["std::time::", "tokio::time::"];

/// 测试里秒级字面量的轮询期限或 `timeout` 上限会在负载下假失败；等待事件用 EVENT_LIMIT，刻意的窗口提成具名 const。
pub fn failures(path: &Path, lines: &[&str]) -> Vec<String> {
    if path.extension().and_then(|value| value.to_str()) != Some("rs")
        || path.starts_with(FIXTURES)
        || OWN_TESTS.iter().any(|own| path == Path::new(own))
        || !test_file(path)
    {
        return Vec::new();
    }
    let measured = measured_names(lines);
    lines
        .iter()
        .enumerate()
        .filter(|(index, line)| {
            let next = lines.get(index + 1).copied();
            polling_deadline(line)
                || literal_timeout(line, next)
                || literal_socket_timeout(line, next)
                || literal_upper_bound(line, &measured)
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

/// `let elapsed = started.elapsed();` 先赋值再比较与直接比较 `elapsed()` 是同一个上界。
fn measured_names(lines: &[&str]) -> Vec<String> {
    lines
        .iter()
        .filter(|line| line.contains(".elapsed()"))
        .filter_map(|line| line.trim_start().strip_prefix("let "))
        .map(|binding| binding.strip_prefix("mut ").unwrap_or(binding))
        .map(|binding| {
            binding
                .chars()
                .take_while(|character| character.is_ascii_alphanumeric() || *character == '_')
                .collect::<String>()
        })
        .filter(|name| !name.is_empty())
        .collect()
}

/// `while` 条件是循环窗口不是断言；断言里的耗时上界要写成两个期限的几何中点或具名常量，亚秒值同样拦下。
fn literal_upper_bound(line: &str, measured: &[String]) -> bool {
    if line.trim_start().starts_with("while ") {
        return false;
    }
    ["<= ", "< "].iter().any(|operator| {
        line.match_indices(operator).any(|(start, _)| {
            measured_operand(line[..start].trim_end(), measured)
                && literal_amount(&line[start + operator.len()..]).is_some()
        })
    })
}

fn measured_operand(left: &str, measured: &[String]) -> bool {
    left.ends_with("elapsed()")
        || measured.iter().any(|name| {
            left.strip_suffix(name.as_str()).is_some_and(|prefix| {
                prefix.chars().next_back().is_none_or(|before| {
                    !(before.is_ascii_alphanumeric() || before == '_' || before == '.')
                })
            })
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

/// 连接与读写超时同样是等待对端的上限；`connect_timeout` 的期限可能是第二个实参，所以检查整个实参表。
fn literal_socket_timeout(line: &str, next: Option<&str>) -> bool {
    let connect = line
        .match_indices("connect_timeout(")
        .any(|(start, matched)| {
            let arguments = match line[start + matched.len()..].trim() {
                "" => next.map(str::trim_start).unwrap_or_default(),
                arguments => arguments,
            };
            arguments
                .match_indices("Duration::from_")
                .any(|(at, _)| literal_duration(&arguments[at..]))
        });
    connect
        || ["set_read_timeout(Some(", "set_write_timeout(Some("]
            .iter()
            .any(|call| {
                line.match_indices(call)
                    .any(|(start, _)| literal_duration(&line[start + call.len()..]))
            })
}

/// 轮询期限与 `timeout` 只拦秒级值：亚秒的 `timeout` 多是断言「此刻还没发生」的静默窗口。
fn literal_duration(text: &str) -> bool {
    literal_amount(text).is_some_and(|(amount, minimum)| amount >= minimum)
}

/// 返回字面量的数值与所用单位的秒级门槛：`from_secs` 为 0，`from_millis` 为 1000。
fn literal_amount(text: &str) -> Option<(u64, u64)> {
    let text = PREFIXES
        .iter()
        .find_map(|prefix| text.strip_prefix(prefix))
        .unwrap_or(text);
    let (minimum, digits) = if let Some(digits) = text.strip_prefix("Duration::from_secs(") {
        (0, digits)
    } else {
        (1_000, text.strip_prefix("Duration::from_millis(")?)
    };
    let end = digits.find(')')?;
    let amount = digits[..end].replace('_', "").parse::<u64>().ok()?;
    Some((amount, minimum))
}
