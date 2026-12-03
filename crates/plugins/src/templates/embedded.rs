use std::collections::BTreeMap;
use std::sync::Arc;

/// 编译期或内存内嵌的模板集合（名称 -> 模板源码），用于单二进制部署。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EmbeddedTemplates {
    entries: Arc<BTreeMap<String, String>>,
}

impl EmbeddedTemplates {
    /// 从静态切片构造嵌入式模板集合，常与 `include_str!` 配合使用。
    pub fn from_static(entries: &'static [(&'static str, &'static str)]) -> Self {
        Self::from_map(entries.iter().copied())
    }

    /// 从任意键值对迭代器构造嵌入式模板集合。
    pub fn from_map<K, V>(entries: impl IntoIterator<Item = (K, V)>) -> Self
    where
        K: Into<String>,
        V: Into<String>,
    {
        let map = entries
            .into_iter()
            .map(|(name, source)| (normalize_name(&name.into()), source.into()))
            .collect();
        Self {
            entries: Arc::new(map),
        }
    }

    /// 按模板名读取内嵌源码；包含以 `.` 开头的路径段时返回 `None`。
    pub fn get(&self, name: &str) -> Option<&str> {
        let normalized = normalize_name(name);
        if has_dot_segment(&normalized) {
            return None;
        }
        self.entries.get(&normalized).map(String::as_str)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(crate) fn shared_entries(&self) -> Arc<BTreeMap<String, String>> {
        Arc::clone(&self.entries)
    }
}

pub(crate) fn normalize_name(name: &str) -> String {
    name.trim_start_matches('/').to_owned()
}

pub(crate) fn has_dot_segment(name: &str) -> bool {
    name.split('/').any(|segment| segment.starts_with('.'))
}

#[cfg(test)]
mod tests {
    use super::EmbeddedTemplates;

    #[test]
    fn static_and_map_constructors_lookup_and_reject_dot_segments() {
        let embedded = EmbeddedTemplates::from_static(&[
            ("home.html", "<h1>Home</h1>"),
            ("/partials/nav.html", "<nav></nav>"),
        ]);
        assert_eq!(embedded.len(), 2);
        assert!(!embedded.is_empty());
        assert_eq!(embedded.get("home.html"), Some("<h1>Home</h1>"));
        assert_eq!(embedded.get("partials/nav.html"), Some("<nav></nav>"));
        assert_eq!(embedded.get("../secret.html"), None);
        assert_eq!(embedded.get("./home.html"), None);
        assert_eq!(embedded.get("partials/.hidden.html"), None);

        let mapped = EmbeddedTemplates::from_map([("a.txt", "ok")]);
        assert_eq!(mapped.get("a.txt"), Some("ok"));
    }
}
