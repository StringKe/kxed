use super::{join, Tracked};
use std::collections::BTreeMap;

/// 只有 info string 为 `text layout` 的代码块是目录树合同，其余 `text` 块是示意图。
const INFO: &str = "text layout";
const INDENT: usize = 2;

struct Entry {
    line: usize,
    path: String,
    dir: bool,
    parent: String,
}

pub fn check(document: &str, source: &str, tracked: &Tracked) -> Vec<String> {
    let mut failures = Vec::new();
    for (start, block) in blocks(source) {
        failures.extend(check_block(document, start, &block, tracked));
    }
    failures
}

fn blocks(source: &str) -> Vec<(usize, Vec<(usize, &str)>)> {
    let mut blocks = Vec::new();
    let mut current: Option<(usize, Vec<(usize, &str)>)> = None;
    for (index, line) in source.lines().enumerate() {
        let number = index + 1;
        let trimmed = line.trim();
        if let Some((_, lines)) = current.as_mut() {
            if trimmed.starts_with("```") {
                blocks.extend(current.take());
            } else {
                lines.push((number, line));
            }
        } else if trimmed.strip_prefix("```").map(str::trim) == Some(INFO) {
            current = Some((number, Vec::new()));
        }
    }
    blocks
}

fn check_block(
    document: &str,
    start: usize,
    lines: &[(usize, &str)],
    tracked: &Tracked,
) -> Vec<String> {
    let mut failures = Vec::new();
    let mut lines = lines
        .iter()
        .filter(|(_, line)| !line.trim().is_empty())
        .peekable();
    let mut root = (start, String::new());
    let mut base = 0;
    if let Some((number, line)) = lines.peek() {
        let token = line.trim();
        if !line.starts_with(' ') && token.ends_with('/') && !token.contains(char::is_whitespace) {
            root = (*number, token.trim_end_matches('/').to_string());
            base = 1;
            lines.next();
        }
    }
    let mut entries = Vec::new();
    let mut open: Vec<(usize, String)> = Vec::new();
    for (number, line) in lines {
        let indent = line.len() - line.trim_start_matches(' ').len();
        let token = line.split_whitespace().next().unwrap_or_default();
        if indent % INDENT != 0 || indent / INDENT < base {
            failures.push(format!("{document}:{number} indents {token} by {indent} spaces; use {INDENT} per level below the block root"));
            continue;
        }
        let depth = indent / INDENT - base;
        open.retain(|(level, _)| *level < depth);
        let parent = match depth {
            0 => root.1.clone(),
            _ => match open.last() {
                Some((level, dir)) if *level + 1 == depth => dir.clone(),
                _ => {
                    failures.push(format!(
                        "{document}:{number} {token} is indented under no listed directory"
                    ));
                    continue;
                }
            },
        };
        let Some(path) = join(&parent, token) else {
            failures.push(format!(
                "{document}:{number} lists {token} outside the repository"
            ));
            continue;
        };
        let dir = token.ends_with('/');
        if dir {
            open.push((depth, path.clone()));
        }
        entries.push(Entry {
            line: *number,
            path,
            dir,
            parent,
        });
    }
    failures.extend(existence(document, &entries, tracked));
    failures.extend(omitted_dirs(document, &root, &entries, tracked));
    failures.extend(omitted_rust_files(document, &entries, tracked));
    failures
}

fn existence(document: &str, entries: &[Entry], tracked: &Tracked) -> Vec<String> {
    let mut failures = Vec::new();
    for entry in entries {
        let (line, path) = (entry.line, &entry.path);
        match (entry.dir, tracked.is_dir(path), tracked.is_file(path)) {
            (true, true, _) | (false, _, true) => {}
            (true, false, true) => failures.push(format!(
                "{document}:{line} lists {path}/ as a directory but it is a file"
            )),
            (false, true, false) => failures.push(format!(
                "{document}:{line} lists {path} as a file but it is a directory"
            )),
            _ => failures.push(format!(
                "{document}:{line} lists {path} but it does not exist"
            )),
        }
    }
    failures
}

/// 列出了子项的目录必须列全直接子目录；`src/bin/` 这类多段条目让首段 `src` 算作已列出。
fn omitted_dirs(
    document: &str,
    root: &(usize, String),
    entries: &[Entry],
    tracked: &Tracked,
) -> Vec<String> {
    let mut listed: BTreeMap<&str, (usize, Vec<&str>)> = BTreeMap::new();
    for entry in entries {
        let line = if entry.parent == root.1 {
            root.0
        } else {
            entries
                .iter()
                .find(|dir| dir.dir && dir.path == entry.parent)
                .map_or(root.0, |dir| dir.line)
        };
        listed
            .entry(entry.parent.as_str())
            .or_insert((line, Vec::new()))
            .1
            .push(entry.path.as_str());
    }
    let mut failures = Vec::new();
    for (dir, (line, children)) in listed {
        if !tracked.is_dir(dir) {
            continue;
        }
        for name in tracked.child_dirs(dir) {
            let child = join(dir, &name).unwrap_or(name);
            let prefix = format!("{child}/");
            if !children
                .iter()
                .any(|path| *path == child || path.starts_with(&prefix))
            {
                failures.push(format!("{document}:{line} {} omits {child}/", shown(dir)));
            }
        }
    }
    failures
}

/// 只要列了某目录下的一个 `.rs` 文件，就必须列全该目录直接的 `.rs` 文件。
fn omitted_rust_files(document: &str, entries: &[Entry], tracked: &Tracked) -> Vec<String> {
    let mut listed: BTreeMap<&str, (usize, Vec<&str>)> = BTreeMap::new();
    for entry in entries
        .iter()
        .filter(|entry| !entry.dir && entry.path.ends_with(".rs"))
    {
        let dir = entry.path.rsplit_once('/').map_or("", |(dir, _)| dir);
        listed
            .entry(dir)
            .or_insert((entry.line, Vec::new()))
            .1
            .push(entry.path.as_str());
    }
    let mut failures = Vec::new();
    for (dir, (line, files)) in listed {
        for name in tracked.rust_files(dir) {
            let file = join(dir, &name).unwrap_or(name);
            if !files.contains(&file.as_str()) {
                failures.push(format!("{document}:{line} {} omits {file}", shown(dir)));
            }
        }
    }
    failures
}

fn shown(dir: &str) -> String {
    if dir.is_empty() {
        "the repository root".to_string()
    } else {
        format!("{dir}/")
    }
}
