//! 行内代码里带 `/` 的仓库文件路径要真实存在。路径按「所在包目录 -> 文档目录 -> 仓库根」依次解析，
//! 任一处存在即可；`session.toml` 这类裸文件名、教程里读者工程的文件、生成产物与历史记录不检查。

use super::markdown::outline;
use super::{join, Tracked};

/// 只认这些扩展名，`tasks.execution.enabled` 这类配置键与 `1.98.1` 这类版本号不当作路径。
const EXTENSIONS: &[&str] = &[
    "rs", "toml", "md", "yaml", "yml", "json", "ts", "js", "mjs", "sh", "lock", "sql", "css",
    "html", "txt", "lua", "proto", "conf", "service", "svg", "png",
];
/// 构建产物目录。
const SKIPPED_ROOTS: &[&str] = &["target/"];
/// 包外文档里以这些目录开头的路径指读者应用的标准布局，包内文档仍按包目录解析。
const APPLICATION_ROOTS: &[&str] = &["src/", "config/", "secrets/", "environments/"];

pub fn skipped(document: &str, readers_projects: &[String]) -> bool {
    document == "CHANGELOG.md"
        || document.starts_with("docs/verification/")
        || readers_projects.iter().any(|project| project == document)
}

pub fn check(document: &str, source: &str, tracked: &Tracked) -> Vec<String> {
    let dir = document.rsplit_once('/').map_or("", |(dir, _)| dir);
    let package = package_dir(dir, tracked);
    let mut failures = Vec::new();
    for (line, code) in outline(source).inline_code {
        let Some(path) = repository_path(&code) else {
            continue;
        };
        if package.is_none() && APPLICATION_ROOTS.iter().any(|root| path.starts_with(root)) {
            continue;
        }
        let bases = [package.as_deref(), Some(dir), Some("")];
        let found = bases
            .into_iter()
            .flatten()
            .filter_map(|base| join(base, path))
            .any(|candidate| tracked.is_file(&candidate) || tracked.is_dir(&candidate));
        if !found {
            failures.push(format!("{document}:{line}: `{code}` is not a file in the package, next to the document or under the repository root"));
        }
    }
    failures
}

/// 文档所在目录或最近的上级目录里有 `Cargo.toml` 时，它就是包目录。
fn package_dir(dir: &str, tracked: &Tracked) -> Option<String> {
    let mut current = dir.to_owned();
    loop {
        let manifest = if current.is_empty() {
            "Cargo.toml".to_owned()
        } else {
            format!("{current}/Cargo.toml")
        };
        if !current.is_empty() && tracked.is_file(&manifest) {
            return Some(current);
        }
        let (parent, _) = current.rsplit_once('/')?;
        current = parent.to_owned();
    }
}

/// 形如仓库相对路径的行内代码，去掉 `:行号` 与 `#锚点`；其他写法返回 None。
pub fn repository_path(code: &str) -> Option<&str> {
    let code = code.trim();
    let code = code.split('#').next().unwrap_or_default();
    let code =
        code.trim_end_matches(|character: char| character.is_ascii_digit() || character == ':');
    let code = code.strip_prefix("./").unwrap_or(code);
    let forbidden = |character: char| {
        character.is_whitespace() || "*?{}<>$[]()=,;|'\"`\\@!%&+".contains(character)
    };
    if !code.contains('/')
        || code.contains(forbidden)
        || code.contains("://")
        || code.contains("::")
        || code.starts_with(['/', '~', '-', '.']) && !code.starts_with("../")
    {
        return None;
    }
    if SKIPPED_ROOTS.iter().any(|root| code.starts_with(root)) {
        return None;
    }
    let name = code.rsplit('/').next().unwrap_or(code);
    let (stem, extension) = name.rsplit_once('.')?;
    (!stem.is_empty() && EXTENSIONS.contains(&extension)).then_some(code)
}
