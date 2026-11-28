//! 标题 id 与 HTML 转义。

use std::collections::{HashMap, HashSet};

/// 一篇文档里子页的地址短名：键是去掉序号的二级标题，值是 `nav` 配置之外单独登记的小写英文短名。
pub type PartNames = HashMap<String, String>;

/// 标题开头的「12. 」序号，子页地址不带它。
fn without_number(heading: &str) -> &str {
    let text = heading.trim();
    let rest = text.trim_start_matches(|character: char| character.is_ascii_digit());
    match rest.strip_prefix('.') {
        Some(title) if rest.len() < text.len() => title.trim_start(),
        _ => text,
    }
}

/// 子页地址里的一段：登记过短名就用它；没登记时纯 ASCII 标题转成小写短名；其余退回标题 id。
/// 同一篇里重名的依次加 `-2`、`-3`，保证每页地址唯一。
pub fn part_slug(
    heading: &str,
    id: &str,
    names: &PartNames,
    taken: &mut HashSet<String>,
) -> String {
    let title = without_number(heading);
    let base = names
        .get(title)
        .cloned()
        .or_else(|| ascii_slug(title))
        .unwrap_or_else(|| id.to_owned());
    let mut slug = base.clone();
    let mut count = 1;
    while !taken.insert(slug.clone()) {
        count += 1;
        slug = format!("{base}-{count}");
    }
    slug
}

fn ascii_slug(title: &str) -> Option<String> {
    if !title.is_ascii() {
        return None;
    }
    let words: Vec<String> = title
        .split(|character: char| !character.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    (!words.is_empty()).then(|| words.join("-"))
}

pub fn escape(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            '\'' => output.push_str("&#39;"),
            other => output.push(other),
        }
    }
    output
}

/// 原始 HTML 里手写的 `id="..."` 锚点（如表格单元里的 `<a id="x">`），拆成子页后链接也要找到它们所在的页。
pub fn raw_ids(html: &str) -> impl Iterator<Item = String> + '_ {
    html.split(" id=\"")
        .skip(1)
        .filter_map(|rest| rest.split_once('"').map(|(id, _)| id.to_owned()))
        .filter(|id| !id.is_empty())
}

/// 标题锚点生成器：保留字母、数字（含 CJK）、`-` 与 `_`，空格转为 `-`，其余字符剔除；同名锚点依次追加 `-1`、`-2`。
#[derive(Default)]
pub struct Slugger {
    seen: HashMap<String, usize>,
}

impl Slugger {
    pub fn anchor(&mut self, heading: &str) -> String {
        let base: String = heading
            .trim()
            .chars()
            .flat_map(char::to_lowercase)
            .filter_map(|character| match character {
                ' ' => Some('-'),
                '-' | '_' => Some(character),
                other if other.is_alphanumeric() => Some(other),
                _ => None,
            })
            .collect();
        let mut result = base.clone();
        while self.seen.contains_key(&result) {
            let count = self.seen.entry(base.clone()).or_insert(0);
            *count += 1;
            result = format!("{base}-{count}");
        }
        self.seen.insert(result.clone(), 0);
        result
    }
}
