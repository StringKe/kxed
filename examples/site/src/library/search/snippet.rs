//! 搜索结果的摘要：取命中词所在的完整句子，过长时收到命中词所在的短句。代码路径里的字面命中不算。

/// 摘要最多这么多个字符。
const LIMIT: usize = 80;

/// 逐字符转小写，只在字节长度不变时替换，原文与小写副本的字节偏移因此一一对应，摘要能从原文截取。
pub fn fold(text: &str) -> String {
    text.chars()
        .map(|character| match character.to_lowercase().next() {
            Some(lower) if lower.len_utf8() == character.len_utf8() => lower,
            _ => character,
        })
        .collect()
}

/// 正文第一句，文档级结果没有命中位置时用它说明这篇讲什么。
pub fn lead(text: &str) -> Option<String> {
    let (start, end) =
        sentences(text).find(|(start, end)| !text[*start..*end].trim().is_empty())?;
    Some(clip(text[start..end].trim_end(), 0))
}

/// 含最多不同搜索词的那一句（同分取靠前的），没有任何词在正文里真正出现时返回 `None`。
pub fn best(text: &str, lower: &str, words: &[String]) -> Option<String> {
    let mut best: Option<(usize, usize, usize, usize)> = None;
    for (start, end) in sentences(text) {
        let found: Vec<usize> = words
            .iter()
            .filter_map(|word| occurrence(&lower[start..end], word).map(|at| start + at))
            .collect();
        if found.is_empty() || best.is_some_and(|(score, ..)| score >= found.len()) {
            continue;
        }
        best = Some((found.len(), start, end, found[0]));
    }
    let (_, start, end, at) = best?;
    Some(clip(text[start..end].trim_end(), at - start))
}

/// 摘要里命中词所在的短句，用来判断两条摘要是不是相同引导短句配不同后半段。
pub fn gist(description: &str, words: &[String]) -> String {
    let lower = fold(description);
    clauses(description)
        .into_iter()
        .map(|(start, end)| (&description[start..end], &lower[start..end]))
        .find(|(_, clause)| words.iter().any(|word| clause.contains(word.as_str())))
        .map_or(description, |(clause, _)| clause)
        .trim_matches(|character: char| {
            character.is_whitespace() || "，、；：,;:…。".contains(character)
        })
        .to_owned()
}

/// 词条定义的摘要：定义不长时原样，过长时收到前面的短句。
pub fn excerpt(text: &str) -> String {
    clip(text, 0)
}

/// 词在句子里第一次不属于代码路径的位置。
fn occurrence(sentence: &str, word: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(found) = sentence[from..].find(word) {
        let at = from + found;
        if !inside_path(sentence, at, word.len()) {
            return Some(at);
        }
        from = at + word.len();
    }
    None
}

/// 命中所在的、以空白分隔的片段像仓库路径（含 `/` 且有扩展名或多级目录）。
fn inside_path(sentence: &str, at: usize, length: usize) -> bool {
    let start = sentence[..at]
        .char_indices()
        .rev()
        .find(|(_, character)| character.is_whitespace())
        .map_or(0, |(index, character)| index + character.len_utf8());
    let end = sentence[at + length..]
        .find(char::is_whitespace)
        .map_or(sentence.len(), |index| at + length + index);
    let token = &sentence[start..end];
    let slashes = token.matches('/').count();
    slashes >= 2 || (slashes == 1 && token.contains('.'))
}

/// 句子的字节区间：换行、句号类标点之后断开；`.` 只在后面是空白或结尾时算句号，`Cargo.toml` 不会被切开。
fn sentences(text: &str) -> impl Iterator<Item = (usize, usize)> + '_ {
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    std::iter::from_fn(move || {
        while let Some((index, character)) = chars.next() {
            let end = index + character.len_utf8();
            let ends = match character {
                '\n' | '。' | '！' | '？' | '!' | '?' => true,
                '.' => chars.peek().is_none_or(|(_, next)| next.is_whitespace()),
                _ => false,
            };
            if ends {
                let range = (start, end);
                start = end;
                return Some(range);
            }
        }
        (start < text.len()).then(|| {
            let range = (start, text.len());
            start = text.len();
            range
        })
    })
}

/// 句子不超过上限时原样返回，否则以命中位置所在的短句为中心，向两侧加短句到上限；单个短句也超限时按字符截。
fn clip(sentence: &str, at: usize) -> String {
    let line = collapse(sentence);
    if line.chars().count() <= LIMIT {
        return line;
    }
    let at = at.min(sentence.len());
    let clauses = clauses(sentence);
    let Some(mut index) = clauses
        .iter()
        .position(|(start, end)| (*start..*end).contains(&at))
    else {
        return truncate(&line);
    };
    let (mut from, mut to) = clauses[index];
    let size = |from: usize, to: usize| collapse(&sentence[from..to]).chars().count();
    if size(from, to) > LIMIT {
        return truncate(&collapse(&sentence[from..to]));
    }
    let mut left_turn = false;
    loop {
        let before = index
            .checked_sub(1)
            .map(|i| clauses[i])
            .filter(|(start, _)| size(*start, to) <= LIMIT);
        let after = clauses
            .iter()
            .find(|(start, _)| *start == to)
            .copied()
            .filter(|(_, end)| size(from, *end) <= LIMIT);
        // 两侧都放得下时轮流各加一个短句，命中的短句才不会被挤到摘要的一头。
        match (before, after) {
            (None, None) => break,
            (Some((start, _)), None) => {
                index -= 1;
                from = start;
            }
            (None, Some((_, end))) => to = end,
            (Some((start, _)), Some((_, end))) => {
                if left_turn {
                    index -= 1;
                    from = start;
                } else {
                    to = end;
                }
                left_turn = !left_turn;
            }
        }
    }
    let body = collapse(&sentence[from..to]);
    let head = if from > 0 { "…" } else { "" };
    let tail = if to < sentence.len() { "…" } else { "" };
    format!(
        "{head}{}{tail}",
        body.trim_matches(['，', '、', '；', '：', ',', ';'])
    )
}

/// 短句的字节区间：逗号、顿号、分号与冒号之后断开。
fn clauses(sentence: &str) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut start = 0;
    let mut chars = sentence.char_indices().peekable();
    while let Some((index, character)) = chars.next() {
        let breaks = match character {
            '，' | '、' | '；' | '：' | ';' => true,
            ',' => chars.peek().is_none_or(|(_, next)| next.is_whitespace()),
            _ => false,
        };
        if breaks {
            let end = index + character.len_utf8();
            found.push((start, end));
            start = end;
        }
    }
    if start < sentence.len() {
        found.push((start, sentence.len()));
    }
    found
}

fn truncate(line: &str) -> String {
    let body: String = line.chars().take(LIMIT).collect();
    format!("{body}…")
}

fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::{best, fold, gist, lead};

    fn find(text: &str, words: &[&str]) -> Option<String> {
        let words: Vec<String> = words.iter().map(|word| fold(word)).collect();
        best(text, &fold(text), &words)
    }

    #[test]
    fn the_snippet_is_the_whole_sentence_around_the_hit() {
        let text = "第一句没有关键词。Task 用尽重试后进死信，等人处理。第三句也没有。";
        assert_eq!(
            find(text, &["死信"]).as_deref(),
            Some("Task 用尽重试后进死信，等人处理。")
        );
    }

    #[test]
    fn a_sentence_with_more_of_the_words_wins() {
        let text = "Resident 有 owner。Resident 的 owner 由 HRW 选出。";
        assert_eq!(
            find(text, &["resident", "hrw"]).as_deref(),
            Some("Resident 的 owner 由 HRW 选出。")
        );
    }

    #[test]
    fn hits_inside_code_paths_do_not_count() {
        let text = "实现在 crates/kxed/src/runtime/operations.rs 里。\nruntime 的连接计数在别处。";
        assert_eq!(
            find(text, &["runtime"]).as_deref(),
            Some("runtime 的连接计数在别处。")
        );
        assert_eq!(
            find("见 crates/kxed/src/runtime/mod.rs。", &["runtime"]),
            None
        );
        assert!(find("配置 Cargo.toml 即可。", &["toml"]).is_some());
    }

    #[test]
    fn the_gist_is_the_clause_around_the_hit() {
        let words = vec![fold("cargo.toml")];
        assert_eq!(
            gist("新建 Cargo.toml，打开 SQLite 驱动：", &words),
            gist("新建 Cargo.toml：", &words)
        );
        assert_ne!(
            gist("配置在 Cargo.toml 里。", &words),
            gist("新建 Cargo.toml：", &words)
        );
    }

    #[test]
    fn multibyte_whitespace_around_a_hit_does_not_split_a_character() {
        let text = "段落\u{2029}sync\u{3000}说明 \u{2028}sync 结束。";
        assert!(find(text, &["s"]).is_some());
        assert!(find(text, &["sync"]).is_some());
    }

    #[test]
    fn a_long_sentence_shrinks_to_the_clauses_around_the_hit() {
        let text = "先说一件和主题无关的事情，再讲另一件同样无关的事情，还有一段铺垫用的废话，再补一段铺垫用的废话，然后才轮到死信队列的处理方式，接着是一段很长很长的收尾说明文字，还有一段收尾用的废话，再补一段收尾用的废话，最后补一句没有意义的话。";
        let snippet = find(text, &["死信"]).unwrap();
        assert!(snippet.contains("死信队列的处理方式"), "{snippet}");
        assert!(snippet.chars().count() <= 82, "{snippet}");
        assert!(
            snippet.starts_with('…') && snippet.ends_with('…'),
            "{snippet}"
        );
    }

    #[test]
    fn the_lead_is_the_first_sentence() {
        assert_eq!(
            lead("\n本篇做出最小的进程。后面还有。").as_deref(),
            Some("本篇做出最小的进程。")
        );
        assert_eq!(lead(""), None);
    }
}
