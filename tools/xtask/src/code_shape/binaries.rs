//! cargo 自动发现的编译目标与各自经 `mod` 引入的文件，供按二进制核对的规则使用；不展开宏与 cfg。

use super::layout::module_name;
use std::collections::BTreeSet;

const TARGET_DIRS: &[&str] = &["tests", "examples", "benches"];

pub struct Binary {
    pub root: String,
    pub files: Vec<String>,
}

/// `names` 是相对仓库根的已跟踪路径，`read` 按同样的路径读源码。
/// lib 之外的目标还链接同包 lib 的生产代码，`#[cfg(test)]` 的模块只算进 lib 自己的单测二进制。
pub fn binaries(names: &[String], read: &dyn Fn(&str) -> Option<String>) -> Vec<Binary> {
    let all: BTreeSet<&str> = names.iter().map(String::as_str).collect();
    let mut binaries = Vec::new();
    for name in names {
        let Some((package, is_lib)) = target_root(name, &all) else {
            continue;
        };
        let mut files = walk(name, false, &all, read);
        let lib = format!("{package}/src/lib.rs");
        if !is_lib && all.contains(lib.as_str()) {
            for file in walk(&lib, true, &all, read) {
                if !files.contains(&file) {
                    files.push(file);
                }
            }
        }
        binaries.push(Binary {
            root: name.clone(),
            files,
        });
    }
    binaries
}

/// 返回目标所在的包目录与它是不是 lib。
fn target_root(name: &str, all: &BTreeSet<&str>) -> Option<(String, bool)> {
    if !name.ends_with(".rs") {
        return None;
    }
    let segments: Vec<&str> = name.split('/').collect();
    let count = segments.len();
    let at = |back: usize| count.checked_sub(back).map(|index| segments[index]);
    let file = segments[count - 1];
    let depth = match (at(4), at(3), at(2)) {
        (_, Some("src"), Some("bin")) => 3,
        (Some("src"), Some("bin"), _) if file == "main.rs" => 4,
        (_, _, Some("src")) if file == "lib.rs" || file == "main.rs" => 2,
        (_, _, Some(dir)) if TARGET_DIRS.contains(&dir) => 2,
        (_, Some(dir), _) if TARGET_DIRS.contains(&dir) && file == "main.rs" => 3,
        _ => return None,
    };
    let package = segments.get(..count.checked_sub(depth)?)?.join("/");
    let manifest = format!("{package}/Cargo.toml");
    let is_lib = depth == 2 && at(2) == Some("src") && file == "lib.rs";
    (!package.is_empty() && all.contains(manifest.as_str())).then_some((package, is_lib))
}

/// 从目标入口沿 `mod x;` 走到全部文件；找不到的模块（宏生成、内联块里的声明）跳过。
fn walk(
    root: &str,
    production: bool,
    all: &BTreeSet<&str>,
    read: &dyn Fn(&str) -> Option<String>,
) -> Vec<String> {
    let mut files = Vec::new();
    let mut pending = vec![(root.to_owned(), true)];
    while let Some((file, is_root)) = pending.pop() {
        if files.contains(&file) || production && is_test_file(&file) {
            continue;
        }
        let Some(source) = read(&file) else {
            continue;
        };
        let directory = file.rsplit_once('/').map_or("", |(dir, _)| dir).to_owned();
        let stem = file.trim_end_matches(".rs");
        let owns_dir = is_root || file.ends_with("/mod.rs");
        let children = if owns_dir {
            directory.clone()
        } else {
            stem.to_owned()
        };
        let lines: Vec<&str> = source.lines().collect();
        let mut modules = Vec::new();
        for (index, line) in lines.iter().enumerate() {
            let line = line.trim();
            let Some(name) = line.ends_with(';').then(|| module_name(line)).flatten() else {
                continue;
            };
            let attributes = attributes_above(&lines, index);
            if production
                && attributes
                    .iter()
                    .any(|a| a.replace(' ', "") == "#[cfg(test)]")
            {
                continue;
            }
            let explicit = attributes
                .iter()
                .find_map(|attribute| path_value(attribute));
            let candidates = match explicit {
                Some(path) => vec![join(&directory, path)],
                None => vec![
                    join(&children, &format!("{name}.rs")),
                    join(&children, &format!("{name}/mod.rs")),
                ],
            };
            if let Some(found) = candidates
                .into_iter()
                .find(|path| all.contains(path.as_str()))
            {
                modules.push((found, false));
            }
        }
        pending.extend(modules.into_iter().rev());
        files.push(file);
    }
    files
}

fn is_test_file(file: &str) -> bool {
    let name = file.rsplit('/').next().unwrap_or(file);
    let inside = file.split_once("/src/").map_or("", |(_, rest)| rest);
    name == "tests.rs"
        || name.ends_with("_tests.rs")
        || inside.split('/').any(|part| part == "tests")
}

/// 紧挨在 `index` 行之上的属性行，跳过其间的注释。
fn attributes_above<'a>(lines: &[&'a str], index: usize) -> Vec<&'a str> {
    lines[..index]
        .iter()
        .rev()
        .map(|line| line.trim())
        .take_while(|line| line.starts_with("#[") || line.starts_with("//"))
        .filter(|line| line.starts_with("#["))
        .collect()
}

fn path_value(attribute: &str) -> Option<&str> {
    let value = attribute
        .strip_prefix("#[path")?
        .trim_start()
        .strip_prefix('=')?;
    value
        .trim_start()
        .strip_prefix('"')?
        .split_once('"')
        .map(|(path, _)| path)
}

fn join(base: &str, relative: &str) -> String {
    let mut parts: Vec<&str> = base.split('/').filter(|part| !part.is_empty()).collect();
    for part in relative.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}
