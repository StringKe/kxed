//! 从 HEAD 的 UPGRADING 起逐个提交退回，追踪小节标题与表格行数的变化；改名按锚点配对，配不上的改名由 `breaks` 报出。

use super::upgrading::UPGRADING;
use super::upgrading_history::{Change, Hunk};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn lines(text: &str) -> Vec<String> {
    text.lines().map(str::to_owned).collect()
}

/// 自下而上逐个 hunk 换回删掉的行，把改后文本退回改前，上方的行号因此不受影响。
fn undo(lines: &mut Vec<String>, hunks: &[Hunk]) {
    for hunk in hunks.iter().rev() {
        let start = if hunk.added == 0 {
            hunk.start
        } else {
            hunk.start.saturating_sub(1)
        };
        let end = (start + hunk.added).min(lines.len());
        lines.splice(start.min(end)..end, hunk.removed.iter().cloned());
    }
}

/// 按出现顺序的（小节标题, 代码块之外的表格行数），分隔行不算。
pub(super) fn rows(lines: &[String]) -> Vec<(String, usize)> {
    let mut counts: Vec<(String, usize)> = Vec::new();
    let mut section: Option<usize> = None;
    let mut fenced = false;
    for line in lines {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        } else if let Some(title) = line.strip_prefix("## ").filter(|_| !fenced) {
            let title = title.trim();
            section = Some(match counts.iter().position(|(known, _)| known == title) {
                Some(index) => index,
                None => {
                    counts.push((title.to_owned(), 0));
                    counts.len() - 1
                }
            });
        } else if let Some(index) = section.filter(|_| !fenced) {
            let cells = line.trim_start().strip_prefix('|').map(str::trim_start);
            if cells.is_some_and(|cells| !cells.starts_with("---") && !cells.starts_with(":-")) {
                counts[index].1 += 1;
            }
        }
    }
    counts
}

/// 同一锚点之后（两边都有的标题作锚点）消失的旧标题与新出现的标题。
fn orphan_groups(
    before: &[(String, usize)],
    after: &[(String, usize)],
) -> Vec<(Vec<String>, Vec<String>)> {
    let titles = |rows: &[(String, usize)]| {
        rows.iter()
            .map(|(title, _)| title.clone())
            .collect::<BTreeSet<_>>()
    };
    let (kept_before, kept_after) = (titles(before), titles(after));
    let orphans = |rows: &[(String, usize)], other: &BTreeSet<String>| {
        let mut anchor: Option<String> = None;
        let mut found: BTreeMap<Option<String>, Vec<String>> = BTreeMap::new();
        for (title, _) in rows {
            if other.contains(title) {
                anchor = Some(title.clone());
            } else {
                found.entry(anchor.clone()).or_default().push(title.clone());
            }
        }
        found
    };
    let mut added = orphans(after, &kept_before);
    orphans(before, &kept_after)
        .into_iter()
        .filter_map(|(anchor, old)| Some((old, added.remove(&anchor)?)))
        .collect()
}

/// 改前标题 -> 改后标题：同一锚点之后消失的旧标题与新出现的标题个数相同时按顺序配对。
pub(super) fn renames(
    before: &[(String, usize)],
    after: &[(String, usize)],
) -> BTreeMap<String, String> {
    orphan_groups(before, after)
        .into_iter()
        .filter(|(old, new)| old.len() == new.len())
        .flat_map(|(old, new)| old.into_iter().zip(new))
        .collect()
}

/// （HEAD 里的小节标题, 提交, 日期），由新到旧：从 `head` 起逐个提交退回，代码提交让小节表格行变多时记下它；被删掉的小节不再追溯。
pub(super) fn gains(head: &str, changes: &[Change]) -> Vec<(String, String, String)> {
    trace(head, changes).0
}

/// 某个提交让现行小节的旧标题消失、新标题个数不同，改名配不上，此前的加行提交无法再归到现行小节。
pub(super) fn breaks(head: &str, changes: &[Change]) -> Vec<String> {
    trace(head, changes).1
}

type Gains = Vec<(String, String, String)>;

fn trace(head: &str, changes: &[Change]) -> (Gains, Vec<String>) {
    let mut lines = lines(head);
    let mut after = rows(&lines);
    let mut keys: BTreeMap<String, Option<String>> = after
        .iter()
        .map(|(title, _)| (title.clone(), Some(title.clone())))
        .collect();
    let mut found = Vec::new();
    let mut broken = Vec::new();
    for change in changes {
        undo(&mut lines, &change.hunks);
        let before = rows(&lines);
        let renamed = renames(&before, &after);
        for (old, new) in orphan_groups(&before, &after) {
            let traced = new
                .iter()
                .any(|title| keys.get(title).is_some_and(Option::is_some));
            if old.len() != new.len() && traced {
                let short = &change.commit[..change.commit.len().min(8)];
                broken.push(format!("{UPGRADING}: commit `{short}`（{}） is where section(s) {} became {}, but the counts differ so the rename cannot be followed and earlier commits that added rows cannot be matched to the current section; rename sections one for one in a single commit, or list the earlier commits by hand under the current title and drop the section from the history", change.date, quoted(&old), quoted(&new)));
            }
        }
        let before_keys: BTreeMap<String, Option<String>> = before
            .iter()
            .map(|(title, _)| {
                let now = renamed.get(title).unwrap_or(title);
                (title.clone(), keys.get(now).cloned().flatten())
            })
            .collect();
        for (title, count) in after.iter().filter(|_| change.code) {
            let Some(key) = keys.get(title).cloned().flatten() else {
                continue;
            };
            let previous: usize = before
                .iter()
                .filter(|(old, _)| before_keys[old].as_ref() == Some(&key))
                .map(|(_, count)| count)
                .sum();
            if *count > previous {
                found.push((key, change.commit.clone(), change.date.clone()));
            }
        }
        after = before;
        keys = before_keys;
    }
    (found, broken)
}

fn quoted(titles: &[String]) -> String {
    titles
        .iter()
        .map(|title| format!("`{title}`"))
        .collect::<Vec<_>>()
        .join(", ")
}
