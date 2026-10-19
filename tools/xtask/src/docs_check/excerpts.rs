//! 写「摘自 <path>」的不编译块声称是源文件原文，示例改了而摘录没跟上时，读者照抄的就是过期写法。块里每一行非注释代码
//! 去掉空白后都要是该文件去掉空白后的子串，rustfmt 折行不影响判定；路径先按文档所在目录解析，再按仓库根。
//! 只示意写法、与示例不逐行相同的块不写「摘自」。

use super::patch_retirement::HISTORY;
use super::{join, markdown, read, Tracked};
use anyhow::Result;
use std::path::Path;

const LEAD: &str = "<!-- 不编译：摘自 ";
/// 路径之后是理由的其余部分。
const PATH_END: &[char] = &['，', ',', ' ', '）', ')'];

pub(super) struct Excerpt<'a> {
    /// 开头 fence 的行号，1 起。
    pub(super) line: usize,
    pub(super) path: &'a str,
    pub(super) body: String,
}

pub(super) fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let mut failures = Vec::new();
    let documents = tracked
        .markdown()
        .filter(|path| !HISTORY.iter().any(|history| path.starts_with(history)));
    for document in documents {
        let source = read(root, document)?;
        let directory = document
            .rsplit_once('/')
            .map_or("", |(directory, _)| directory);
        for excerpt in excerpts(&source) {
            let cited = [join(directory, excerpt.path), Some(excerpt.path.to_owned())]
                .into_iter()
                .flatten()
                .find(|path| tracked.is_file(path));
            match cited {
                Some(path) => failures.extend(mismatches(document, &excerpt, &path, &read(root, &path)?)),
                None => failures.push(format!("{document}:{}: the block says it is excerpted from `{}`, which is not a tracked file relative to this document or the repository root", excerpt.line, excerpt.path)),
            }
        }
    }
    Ok(failures)
}

/// 紧挨 fence 的上一行是 `<!-- 不编译：摘自 <path>，.. -->` 的代码块。
pub(super) fn excerpts(source: &str) -> Vec<Excerpt<'_>> {
    let lines: Vec<&str> = source.lines().collect();
    markdown::outline(source)
        .fences
        .into_iter()
        .filter_map(|fence| {
            let previous = lines.get(fence.line.checked_sub(2)?).copied()?.trim();
            let rest = previous.strip_prefix(LEAD)?;
            let path = &rest[..rest.find(PATH_END).unwrap_or(rest.len())];
            (!path.is_empty()).then_some(Excerpt {
                line: fence.line,
                path,
                body: fence.body,
            })
        })
        .collect()
}

/// 块里不在 `file` 中的代码行；整行注释是摘录对省略部分的说明，不比较。
pub(super) fn mismatches(document: &str, excerpt: &Excerpt, path: &str, file: &str) -> Vec<String> {
    let file = compact(file);
    excerpt
        .body
        .lines()
        .enumerate()
        .filter(|(_, line)| {
            let line = line.trim();
            !line.is_empty() && !line.starts_with("//")
        })
        .filter(|(_, line)| !file.contains(&compact(line)))
        .map(|(offset, line)| format!("{document}:{}: `{}` is not in {path}, which the 不编译 comment says this block is excerpted from; copy the line from the file, or reword the comment if the block only sketches the usage", excerpt.line + 1 + offset, line.trim()))
        .collect()
}

fn compact(text: &str) -> String {
    text.chars()
        .filter(|character| !character.is_whitespace())
        .collect()
}
