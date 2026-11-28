//! 按教程的固定句式从 Markdown 重建工程文件。
//! 句式表封闭校验：代码块前的标记行提到文件路径却不在表里时立即报错，防止漏掉文件假通过。

use anyhow::{bail, Result};
use std::collections::BTreeMap;

const FENCE: &str = "```";
const TRACKED: &[&str] = &["rust", "toml", "css"];
/// docs-check 要求 fence 上方紧挨着写 `<!-- 不编译：理由 -->`，HTML 注释不是文件标记，不能盖掉上方的标题。
const COMMENT: &str = "<!--";

#[derive(Clone, Debug, PartialEq)]
enum Action {
    Create(String),
    Append(String),
    Full(String),
    /// 示意性的局部改动，之后必须出现同一文件的完整内容把它覆盖。
    Fragment(String),
    Skip,
}

enum Marker {
    None,
    Line(usize, String),
    /// 紧挨着上一个代码块；`None` 表示上一个块不是被追踪的语言。
    AfterBlock(Option<Action>),
}

struct Block {
    open: usize,
    action: Option<Action>,
    body: String,
}

/// 一节结束时的工程快照，`heading` 是该节标题；`files` 只在该时刻工程自洽时给出。
pub(super) struct Section {
    pub heading: String,
    pub files: Option<BTreeMap<String, String>>,
}

/// 返回「工程内相对路径 -> 文件内容」。
#[cfg(test)]
pub(super) fn parse(markdown: &str) -> Result<BTreeMap<String, String>> {
    parse_sections(markdown).map(|(files, _)| files)
}

/// 最终工程之外，再按顺序给出每个二级标题结束时的中间工程：读者照着做到任何一节都应能编译。
pub(super) fn parse_sections(markdown: &str) -> Result<(BTreeMap<String, String>, Vec<Section>)> {
    let mut files = BTreeMap::new();
    let mut fragments: BTreeMap<String, usize> = BTreeMap::new();
    let mut marker = Marker::None;
    let mut block: Option<Block> = None;
    let mut sections: Vec<Section> = Vec::new();
    let mut heading: Option<String> = None;
    for (index, line) in markdown.lines().enumerate() {
        let number = index + 1;
        if line.trim() == FENCE {
            if let Some(closed) = block.take() {
                if let Some(action) = &closed.action {
                    apply(&mut files, &mut fragments, action, closed.open, closed.body)?;
                }
                marker = Marker::AfterBlock(closed.action);
                continue;
            }
        }
        if let Some(open) = block.as_mut() {
            open.body.push_str(line);
            open.body.push('\n');
            continue;
        }
        let trimmed = line.trim();
        if let Some(info) = trimmed.strip_prefix(FENCE) {
            let language = info.split([',', ' ']).next().unwrap_or_default();
            let is_demo = info.split([',', ' ']).any(|word| word.starts_with("demo="));
            let action = if TRACKED.contains(&language) && !is_demo {
                Some(action_for(&marker, number)?)
            } else {
                None
            };
            block = Some(Block {
                open: number,
                action,
                body: String::new(),
            });
        } else if !trimmed.is_empty() && !trimmed.starts_with(COMMENT) {
            if let Some(title) = trimmed.strip_prefix("## ") {
                if let Some(previous) = heading.replace(title.to_owned()) {
                    sections.push(snapshot(previous, &files, &fragments));
                }
            }
            marker = Marker::Line(number, trimmed.to_owned());
        }
    }
    if let Some(open) = block {
        bail!("line {}: code block is never closed", open.open);
    }
    if let Some((path, line)) = fragments.into_iter().next() {
        bail!("line {line}: fragment of `{path}` is never followed by its complete content");
    }
    require_modules(&files)?;
    if let Some(last) = heading {
        sections.push(Section {
            heading: last,
            files: Some(files.clone()),
        });
    }
    Ok((files, sections))
}

/// 缺 manifest、留有未补全片段或模块树与文件不对应的中间态是教程有意的半成品，不给出工程。
fn snapshot(
    heading: String,
    files: &BTreeMap<String, String>,
    fragments: &BTreeMap<String, usize>,
) -> Section {
    let complete = fragments.is_empty()
        && require_modules(files).is_ok()
        && declared_modules(files).iter().all(|name| {
            files.contains_key(&format!("src/{name}.rs"))
                || files.contains_key(&format!("src/{name}/mod.rs"))
        });
    Section {
        heading,
        files: complete.then(|| files.clone()),
    }
}

fn declared_modules(files: &BTreeMap<String, String>) -> Vec<String> {
    let Some(main) = files.get("src/main.rs") else {
        return Vec::new();
    };
    main.lines()
        .filter_map(|line| {
            let line = line.trim();
            let line = line
                .strip_prefix("pub(crate) ")
                .or_else(|| line.strip_prefix("pub "))
                .unwrap_or(line);
            line.strip_prefix("mod ")?
                .strip_suffix(';')
                .map(str::to_owned)
        })
        .collect()
}

fn action_for(marker: &Marker, open: usize) -> Result<Action> {
    match marker {
        Marker::None | Marker::AfterBlock(None) => Ok(Action::Skip),
        Marker::Line(number, text) => classify(text, *number),
        Marker::AfterBlock(Some(Action::Fragment(path))) => Ok(Action::Fragment(path.clone())),
        Marker::AfterBlock(Some(Action::Skip)) => Ok(Action::Skip),
        Marker::AfterBlock(Some(_)) => {
            bail!("line {open}: code block directly follows a file's block without its own file marker")
        }
    }
}

fn classify(text: &str, number: usize) -> Result<Action> {
    if let Some(heading) = text.strip_prefix('#') {
        let last = heading.split_whitespace().last().unwrap_or_default();
        return Ok(if is_path(last) {
            Action::Full(last.to_owned())
        } else {
            Action::Skip
        });
    }
    let Some(path) = text
        .split('`')
        .skip(1)
        .step_by(2)
        .find(|token| is_path(token))
    else {
        return Ok(Action::Skip);
    };
    let quoted = format!("`{path}`");
    let path = path.to_owned();
    if text.contains(&format!("新建 {quoted}")) {
        Ok(Action::Create(path))
    } else if text.contains(&format!("在 {quoted} 末尾追加")) {
        Ok(Action::Append(path))
    } else if text == format!("{quoted}：")
        || text.ends_with("完整内容是：")
        || text.ends_with(&format!("写 {quoted}："))
    {
        Ok(Action::Full(path))
    } else if text.starts_with(&format!("{quoted} ")) && text.contains('加') {
        Ok(Action::Fragment(path))
    } else {
        bail!("line {number}: unrecognized file marker before a code block: {text}")
    }
}

/// 工程内相对文件路径：带纯字母扩展名，排除 `/digest`、`App`、`.routes(...)`、`0.1` 与越出工程目录的写法。
fn is_path(token: &str) -> bool {
    let charset = token
        .chars()
        .all(|character| character.is_ascii_alphanumeric() || "_./-".contains(character));
    let inside = !token.starts_with('/')
        && token
            .split('/')
            .all(|component| !component.is_empty() && component != "..");
    let extension = token.rsplit_once('.').is_some_and(|(stem, extension)| {
        !stem.is_empty()
            && !stem.ends_with('/')
            && !extension.is_empty()
            && extension
                .chars()
                .all(|character| character.is_ascii_alphabetic())
    });
    !token.is_empty() && charset && inside && extension
}

fn apply(
    files: &mut BTreeMap<String, String>,
    fragments: &mut BTreeMap<String, usize>,
    action: &Action,
    open: usize,
    body: String,
) -> Result<()> {
    match action {
        Action::Create(path) => {
            if files.insert(path.clone(), body).is_some() {
                bail!("line {open}: `{path}` is created a second time");
            }
        }
        Action::Append(path) => {
            let Some(content) = files.get_mut(path) else {
                bail!("line {open}: append to `{path}` before it is created");
            };
            content.push('\n');
            content.push_str(&body);
        }
        Action::Full(path) => {
            fragments.remove(path);
            files.insert(path.clone(), body);
        }
        Action::Fragment(path) => {
            fragments.entry(path.clone()).or_insert(open);
        }
        Action::Skip => {}
    }
    Ok(())
}

/// cargo 对没有挂进模块树的源文件不做任何检查，漏掉 `mod x;` 时该文件等于没被编译。
fn require_modules(files: &BTreeMap<String, String>) -> Result<()> {
    if !files.contains_key("Cargo.toml") {
        bail!("the guide never gives the content of `Cargo.toml`");
    }
    let Some(main) = files.get("src/main.rs") else {
        bail!("the guide never gives the content of `src/main.rs`");
    };
    for path in files.keys() {
        let Some(name) = path
            .strip_prefix("src/")
            .and_then(|rest| rest.strip_suffix(".rs"))
        else {
            continue;
        };
        if name == "main" || name.contains('/') {
            continue;
        }
        let declared = main.lines().any(|line| {
            let line = line.trim();
            let line = line
                .strip_prefix("pub(crate) ")
                .or_else(|| line.strip_prefix("pub "))
                .unwrap_or(line);
            line == format!("mod {name};")
        });
        if !declared {
            bail!(
                "`src/{name}.rs` is never declared with `mod {name};` in the final `src/main.rs`"
            );
        }
    }
    Ok(())
}
