//! 导航条目的激活判定。判定只看当前请求路径，不看 schema state：
//! 侧栏在换页时整棵重算，把它接到字段取值上只会让同一条菜单在两次渲染里跳变。

use std::sync::Arc;

type ActivePredicate = Arc<dyn Fn(&str) -> bool + Send + Sync>;

/// 激活判定策略。默认是路径前缀：`/orders` 覆盖 `/orders/17`，但不会覆盖 `/orders-archive`。
#[derive(Clone, Default)]
pub enum NavigationActive {
    #[default]
    Prefix,
    Exact,
    Never,
    Custom(ActivePredicate),
}

impl NavigationActive {
    /// 自定义判定。收到的是已规范化的当前路径，不含 query 与末尾斜杠。
    pub fn custom(predicate: impl Fn(&str) -> bool + Send + Sync + 'static) -> Self {
        Self::Custom(Arc::new(predicate))
    }

    pub fn matches(&self, path: &str, url: &str) -> bool {
        match self {
            Self::Prefix => path_starts_with(path, url),
            Self::Exact => normalize_path(path) == normalize_path(url),
            Self::Never => false,
            Self::Custom(predicate) => predicate(path),
        }
    }
}

/// 去掉 query、fragment 与末尾斜杠，根路径保留单个 `/`。
/// 判定两侧都过这一道，`/orders` 与 `/orders/` 因此指向同一条菜单。
pub fn normalize_path(path: &str) -> &str {
    let path = match path.find(['?', '#']) {
        Some(index) => &path[..index],
        None => path,
    };
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        "/"
    } else {
        trimmed
    }
}

/// 前缀匹配按路径段比较，不按字符串比较：字符串前缀会让 `/order` 命中 `/orders`。
fn path_starts_with(path: &str, prefix: &str) -> bool {
    let path = normalize_path(path);
    let prefix = normalize_path(prefix);
    if prefix == "/" {
        return path == "/";
    }
    path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::{normalize_path, NavigationActive};

    #[test]
    fn prefix_matching_compares_path_segments_not_characters() {
        let active = NavigationActive::default();
        assert!(active.matches("/orders/17/edit", "/orders"));
        assert!(active.matches("/orders/", "/orders"));
        assert!(!active.matches("/orders-archive", "/orders"));
        assert!(!active.matches("/", "/orders"));
    }

    #[test]
    fn root_url_only_matches_the_root_path() {
        let active = NavigationActive::default();
        assert!(active.matches("/", "/"));
        assert!(!active.matches("/orders", "/"));
    }

    #[test]
    fn exact_and_custom_strategies_bypass_prefix_semantics() {
        assert!(NavigationActive::Exact.matches("/orders/", "/orders"));
        assert!(!NavigationActive::Exact.matches("/orders/17", "/orders"));
        assert!(!NavigationActive::Never.matches("/orders", "/orders"));
        let custom = NavigationActive::custom(|path| path.ends_with("/edit"));
        assert!(custom.matches("/orders/17/edit", "/anything"));
    }

    #[test]
    fn normalization_drops_query_fragment_and_trailing_slash() {
        assert_eq!(normalize_path("/orders/?page=2"), "/orders");
        assert_eq!(normalize_path("/orders#top"), "/orders");
        assert_eq!(normalize_path("//"), "/");
    }
}
