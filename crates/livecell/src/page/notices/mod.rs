//! browser runtime 自建提示的文案。mount 时按 page locale 解析一份写到 page root，切换语言的响应按新 locale 再给一份，原地重挂后由浏览器写回同一组属性。

#[cfg(test)]
mod tests;

use crate::i18n::PageLanguage;
use std::collections::BTreeMap;

/// 提示与各自的文案项。属性 `data-livecell-<提示>-<项>`、FTL key `livecell-<提示>-<项>` 与浏览器缺省共用这组名字；更近的祖先写同名属性即覆盖单项。
pub(crate) const NOTICES: &[(&str, &[&str])] = &[
    ("expired", &["title", "message", "action"]),
    ("leave", &["title", "message", "stay", "discard"]),
    ("limit", &["title", "message", "dismiss"]),
    ("command-failed", &["title", "message", "retry", "dismiss"]),
    ("command-unsent", &["title", "message"]),
    ("command-waiting", &["title", "message"]),
    ("copy", &["done", "failed", "dismiss"]),
    ("notifications", &["label"]),
    ("escape-blocked", &["unsaved", "locked"]),
    (
        "announce",
        &[
            "results",
            "result",
            "empty",
            "page",
            "sorted-ascending",
            "sorted-descending",
            "moved",
            "transferred",
            "transferred-one",
            "errors",
            "error",
        ],
    ),
];

/// 一种语言下全部提示的文案，键是 `<提示>-<项>`，序列化为 JSON object。
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(transparent)]
pub struct NoticeCopy(BTreeMap<String, String>);

impl NoticeCopy {
    /// 每一项按 `i18n::builtin_text` 的顺序取：应用目录里这种语言的条目，再取 engine 内置目录。
    pub fn resolve(page: &impl PageLanguage) -> Self {
        let builtin = crate::i18n::builtin();
        let mut copy = BTreeMap::new();
        for (notice, items) in NOTICES {
            for item in *items {
                let name = format!("{notice}-{item}");
                let key = format!("livecell-{name}");
                let text = crate::i18n::builtin_text(page, builtin, &key, &[]);
                copy.insert(name, text);
            }
        }
        Self(copy)
    }

    /// 文案项 `<提示>-<项>` 的文本。
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(String::as_str)
    }

    /// `(data-livecell-<提示>-<项>, 文本)`，按名字排序。
    pub fn attributes(&self) -> impl Iterator<Item = (String, &str)> + '_ {
        self.0
            .iter()
            .map(|(name, text)| (format!("data-livecell-{name}"), text.as_str()))
    }
}
