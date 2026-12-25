//! 配置键只经 `KXED__<NS>__<PATH>` 设置，只差一个下划线的变量被加载器静默忽略：compose 里与配置键对应的宿主变量写同一个名字，
//! 生产代码读的单下划线 `KXED_<NAME>` 只有加载器选择器与进程引导变量，部署、示例与测试文档的代码块不用别的单下划线变量。

use super::{Tracked, markdown, patch_retirement, read, sources};
use crate::code_shape::naming::exceptions::HOST_VARIABLES;
use anyhow::Result;
use std::path::Path;

const DEPLOY: &str = "deploy/";
/// 单下划线变量只用于加载器选择器与进程引导；宿主专属的端口与镜像变量只出现在 compose、脚本与部署文档里。
pub const BOOTSTRAP: &[&str] = &[
    "KXED_ENV",
    "KXED_CONFIG_DIR",
    "KXED_ENV_FILE",
    "KXED_LOG_FORMAT",
    "KXED_BUILD_REVISION",
    "KXED_CREDENTIALS_KEY",
    "KXED_CREDENTIALS_KEY_FILE",
];
/// `testing` feature 的测试支持代码按路径算生产代码，它读的 `KXED_TEST_*` 不是配置键。
const TEST_PREFIX: &str = "KXED_TEST_";
const READERS: &[&str] = &["env::var(", "env::var_os(", "option_env!(", ": &str = "];
/// 仓库工具变量 `KXED_<xtask 命令或步骤>_*`，与 NAMING 第 5 节列出的工具同一组。
const REPOSITORY_TOOLS: &[&str] = &[
    "KXED_SERVICES_",
    "KXED_SMOKE_",
    "KXED_UPGRADE_MIX_",
    "KXED_DEPLOY_",
    "KXED_DB_OUTAGE_",
    "KXED_FUZZ_",
];
/// 宿主专属项（端口、IP 与网段、镜像）以这些名字段之一标明。
const HOST_SEGMENTS: &[&str] = &["PORT", "IP", "SUBNET", "IMAGE"];
/// Dockerfile 的构建参数，builder 阶段转成 `KXED_BUILD_REVISION`。
const BUILD_ARGS: &[&str] = &["KXED_REVISION", "KXED_VERSION"];
/// 部署、示例与测试文档里的单下划线变量多是正反例；升级文档整篇是改前改后的示例，旧变量名照原样保留。
const OPERATOR_DOCS: &[&str] = &[DEPLOY, "examples/", "tests/"];

pub fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let mut failures = Vec::new();
    for path in tracked.files() {
        let compose =
            path.starts_with(DEPLOY) && (path.ends_with(".yaml") || path.ends_with(".yml"));
        if compose {
            failures.extend(compose_failures(path, &read(root, path)?));
        } else if sources::is_production(path) {
            failures.extend(reader_failures(path, &read(root, path)?));
        } else if path.ends_with(".md")
            && OPERATOR_DOCS.iter().any(|root| path.starts_with(root))
            && !patch_retirement::is_history(path)
        {
            failures.extend(document_failures(path, &read(root, path)?));
        }
    }
    Ok(failures)
}

/// 文档代码块里读取（`$KXED_X`、`${KXED_X}`）或赋值（`KXED_X=`）的单下划线变量只能是引导变量、测试与基准变量、仓库工具变量、
/// 构建参数或宿主专属项；其余写法被读者当成配置键照抄，加载器静默忽略，局部变量不带 `KXED_` 前缀。
pub fn document_failures(path: &str, source: &str) -> Vec<String> {
    let mut failures = Vec::new();
    for fence in markdown::outline(source).fences {
        for (offset, line) in fence.body.lines().enumerate() {
            for name in written_variables(line) {
                if !is_allowed_in_documents(name) {
                    failures.push(format!("{path}:{}: `{name}` looks like a config variable; set config keys as `KXED__<NS>__<PATH>`, name a shell-local value without the `KXED_` prefix, and a test input `KXED_TEST_<domain>_*`", fence.line + 1 + offset));
                }
            }
        }
    }
    failures
}

/// 行里经 `$`、`${` 读取或以 `=` 赋值的 `KXED_` 单下划线变量。
fn written_variables(line: &str) -> Vec<&str> {
    let mut found = Vec::new();
    for (at, _) in line.match_indices("KXED_") {
        let before = line[..at].chars().next_back();
        let name = variable(&line[at..]);
        if name.starts_with("KXED__") || name.len() == "KXED_".len() {
            continue;
        }
        let read = matches!(before, Some('$' | '{'));
        let assigned = !before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
            && line[at + name.len()..].starts_with('=');
        if read || assigned {
            found.push(name);
        }
    }
    found
}

pub fn is_allowed_in_documents(name: &str) -> bool {
    BOOTSTRAP.contains(&name)
        || BUILD_ARGS.contains(&name)
        || HOST_VARIABLES.contains(&name)
        || name.starts_with(TEST_PREFIX)
        || name.starts_with("KXED_BENCH_")
        || is_tool_or_host(name)
}

/// 仓库工具变量与宿主专属项；脚本与测试代码按同一组名字放行。
pub fn is_tool_or_host(name: &str) -> bool {
    REPOSITORY_TOOLS.iter().any(|tool| name.starts_with(tool))
        || name
            .split('_')
            .any(|segment| HOST_SEGMENTS.contains(&segment))
}

/// `KXED__APP__KEY: ${KXED_APP_KEY:-}` 这类只差下划线的映射：宿主变量写成键名本身；`${KXED_PUBLIC_IP}` 这类宿主专属值不受限。
pub fn compose_failures(path: &str, source: &str) -> Vec<String> {
    let mut failures = Vec::new();
    for (index, line) in source.lines().enumerate() {
        let entry = line.trim_start().trim_start_matches("- ").trim_start();
        let key = variable(entry);
        if !key.starts_with("KXED__") {
            continue;
        }
        let Some((_, value)) = entry[key.len()..].split_once("${") else {
            continue;
        };
        let host = variable(value);
        if host != key && host == key.replace("__", "_") {
            failures.push(format!("{path}:{}: `{key}` is filled from host variable `{host}`; name the host variable `{key}` too", index + 1));
        }
    }
    failures
}

/// 生产代码以字面量读取或定义的 `KXED_<NAME>`（不含 `KXED__` 配置键变量与 `KXED_TEST_*`）必须在 [`BOOTSTRAP`] 或宿主专属项
/// `HOST_VARIABLES` 里（Livecell 的 `LiveBrowser` 读本机 Chrome 路径）；注释行与内联的 `#[cfg(test)] mod .. {` 之后不算生产代码。
pub fn reader_failures(path: &str, source: &str) -> Vec<String> {
    let mut failures = Vec::new();
    let lines: Vec<&str> = source.lines().collect();
    let end = lines
        .windows(2)
        .position(|pair| {
            pair[0].trim() == "#[cfg(test)]"
                && pair[1].trim_start().starts_with("mod ")
                && pair[1].trim_end().ends_with('{')
        })
        .unwrap_or(lines.len());
    for (index, line) in lines[..end].iter().enumerate() {
        if line.trim_start().starts_with("//") {
            continue;
        }
        for reader in READERS {
            for (at, _) in line.match_indices(reader) {
                let Some(literal) = line[at + reader.len()..].trim_start().strip_prefix('"') else {
                    continue;
                };
                let name = variable(literal);
                let whole = literal[name.len()..].starts_with('"');
                if whole
                    && name.starts_with("KXED_")
                    && !name.starts_with("KXED__")
                    && !name.starts_with(TEST_PREFIX)
                    && !BOOTSTRAP.contains(&name)
                    && !HOST_VARIABLES.contains(&name)
                {
                    failures.push(format!("{path}:{}: reads `{name}`; set config keys through `KXED__<NS>__<PATH>`, single-underscore names are only {}", index + 1, BOOTSTRAP.join(", ")));
                }
            }
        }
    }
    failures
}

/// 开头的大写变量名（大写字母、数字与下划线）。
fn variable(text: &str) -> &str {
    let end = text
        .find(|character: char| {
            !(character.is_ascii_uppercase() || character.is_ascii_digit() || character == '_')
        })
        .unwrap_or(text.len());
    &text[..end]
}
