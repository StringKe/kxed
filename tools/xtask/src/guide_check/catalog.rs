//! 教程清单：`docs/guide/NN-<主题>.md` 每篇是一个独立工程，按文件名编号排序；
//! 单文件教程登记在 `SINGLE`。guide-check 传目录列表，docs-check 传 git 跟踪的文件集合。

use anyhow::{Result, bail};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Guide {
    /// `target/guide-check/` 下的工程目录名与日志目录名。
    pub name: String,
    pub document: String,
}

pub(crate) const GUIDE_DIR: &str = "docs/guide";
pub(crate) const SINGLE: &[(&str, &str)] = &[
    ("fly-guide", "crates/livecell/docs/FLY-GUIDE.md"),
    (
        "livecell-component",
        "crates/livecell/docs/LIVECELL-COMPONENT.md",
    ),
];

/// 单文件教程的续篇：接着首篇往下做同一个工程，guide-check 按顺序拼在首篇后面解析。
pub(crate) const SEQUELS: &[(&str, &str)] = &[(
    "crates/livecell/docs/FLY-GUIDE.md",
    "crates/livecell/docs/FLY-GUIDE-DATABASE.md",
)];

/// 分篇文件名的编号，例如 `04-tasks.md` 得 4；`README.md`、`troubleshooting.md` 等不带 `NN-` 前缀的文件不是教程篇。
pub(crate) fn number(file: &str) -> Option<usize> {
    let (prefix, _) = file.strip_suffix(".md")?.split_once('-')?;
    if prefix.len() != 2 || !prefix.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    prefix.parse().ok()
}

/// 分篇按编号排在前，单文件教程在后；编号必须从 01 连续且不重复。
pub(crate) fn guides<'a>(paths: impl IntoIterator<Item = &'a str>) -> Result<Vec<Guide>> {
    let mut pages: BTreeMap<usize, Vec<&str>> = BTreeMap::new();
    for path in paths {
        let Some(file) = path
            .strip_prefix(GUIDE_DIR)
            .and_then(|rest| rest.strip_prefix('/'))
        else {
            continue;
        };
        if file.contains('/') {
            continue;
        }
        if let Some(number) = number(file) {
            pages.entry(number).or_default().push(path);
        }
    }
    let mut guides = Vec::new();
    for (expected, (number, documents)) in (1..).zip(pages) {
        if documents.len() > 1 {
            bail!(
                "{} share the number {number:02}; give each guide page its own number",
                documents.join(" and ")
            );
        }
        if number != expected {
            bail!(
                "{} is numbered {number:02} but the next guide page must be {expected:02}; renumber the pages under {GUIDE_DIR}/ without gaps",
                documents[0]
            );
        }
        let document = documents[0];
        let stem = document
            .rsplit('/')
            .next()
            .and_then(|file| file.strip_suffix(".md"))
            .unwrap_or(document);
        guides.push(Guide {
            name: format!("guide-{stem}"),
            document: document.to_owned(),
        });
    }
    guides.extend(SINGLE.iter().map(|(name, document)| Guide {
        name: (*name).to_owned(),
        document: (*document).to_owned(),
    }));
    Ok(guides)
}

/// `--only <教程路径>` 可重复给出；不给时选全部教程。
pub(crate) fn select(guides: Vec<Guide>, args: &[String]) -> Result<Vec<Guide>> {
    let mut wanted = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match (arg.as_str(), args.next()) {
            ("--only", Some(document)) => wanted.push(document.trim_start_matches("./")),
            ("--only", None) => {
                bail!("--only needs a guide path, for example --only {GUIDE_DIR}/01-start.md")
            }
            (other, _) => bail!("guide-check does not accept `{other}`; use --only <guide path>"),
        }
    }
    if wanted.is_empty() {
        return Ok(guides);
    }
    let known: Vec<&str> = guides.iter().map(|guide| guide.document.as_str()).collect();
    if let Some(unknown) = wanted.iter().find(|document| !known.contains(*document)) {
        bail!(
            "{unknown} is not a guide; choose one of: {}",
            known.join(", ")
        );
    }
    Ok(guides
        .into_iter()
        .filter(|guide| wanted.contains(&guide.document.as_str()))
        .collect())
}
