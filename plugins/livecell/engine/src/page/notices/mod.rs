//! browser runtime 自建提示的文案。mount 时按 page locale 解析一份写到 page root，
//! 切换语言的响应按新 locale 再给一份，原地重挂后由浏览器写回同一组属性。

#[cfg(test)]
mod tests;

use crate::{Catalog, Locale};
use std::collections::BTreeMap;

/// 提示与各自的文案项。属性 `data-livecell-<提示>-<项>`、FTL key `livecell-<提示>-<项>`
/// 与浏览器缺省共用这组名字；更近的祖先写同名属性即覆盖单项。
pub(crate) const NOTICES: &[(&str, &[&str])] = &[
    ("expired", &["title", "message", "action"]),
    ("leave", &["title", "message", "stay", "discard"]),
    ("limit", &["title", "message", "dismiss"]),
    ("command-failed", &["title", "message", "retry", "dismiss"]),
    ("command-waiting", &["title", "message"]),
];

/// 一种语言下全部提示的文案，键是 `<提示>-<项>`，序列化为 JSON object。
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(transparent)]
pub struct NoticeCopy(BTreeMap<String, String>);

impl NoticeCopy {
    /// 每一项先查应用目录里这种语言的条目，再取 engine 内置目录（en 与 zh-CN，其他语言回到 en）。
    /// 应用目录只查这一种语言：沿它的回退链走，应用的英文条目会遮住内置的中文。
    pub fn resolve(catalog: Option<&Catalog>, locale: &Locale) -> Self {
        let builtin = crate::i18n::builtin();
        let mut copy = BTreeMap::new();
        for (notice, items) in NOTICES {
            for item in *items {
                let name = format!("{notice}-{item}");
                let key = format!("livecell-{name}");
                let text = catalog
                    .and_then(|catalog| catalog.get_exact(locale, &key, &[]))
                    .unwrap_or_else(|| builtin.message(locale, &key));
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
