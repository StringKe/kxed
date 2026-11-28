use std::collections::HashMap;

/// 与 GitHub 渲染标题锚点的 github-slugger 一致：字母、数字（含 CJK）、`-`、`_` 保留，空格变 `-`，其余删除。
pub fn slug(heading: &str) -> String {
    heading
        .trim()
        .chars()
        .flat_map(char::to_lowercase)
        .filter_map(|character| match character {
            ' ' => Some('-'),
            '-' | '_' => Some(character),
            other if other.is_alphanumeric() => Some(other),
            _ => None,
        })
        .collect()
}

/// 同一文件里重复的标题依次得到 `-1`、`-2` 后缀。
#[derive(Default)]
pub struct Slugger {
    occurrences: HashMap<String, usize>,
}

impl Slugger {
    pub fn anchor(&mut self, heading: &str) -> String {
        let original = slug(heading);
        let mut result = original.clone();
        while self.occurrences.contains_key(&result) {
            let count = self.occurrences.entry(original.clone()).or_insert(0);
            *count += 1;
            result = format!("{original}-{count}");
        }
        self.occurrences.insert(result.clone(), 0);
        result
    }
}
