use super::{page_warnings, PageRule};
use fnv::FnvHasher;
use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::sync::{Mutex, OnceLock};

/// 去重集合的上限：模板渲染出不同 id 的元素时集合不会随运行时间无界增长，满了整体清空后重新报。
const SEEN_LIMIT: usize = 4096;

static SEEN: OnceLock<Mutex<HashSet<u64>>> = OnceLock::new();

fn admit(seen: &mut HashSet<u64>, page: &str, rule: PageRule, snippet: &str) -> bool {
    let mut hasher = FnvHasher::default();
    (page, rule, snippet).hash(&mut hasher);
    if seen.len() >= SEEN_LIMIT {
        seen.clear();
    }
    seen.insert(hasher.finish())
}

pub(crate) fn report_page(page: &str, html: &str) {
    let seen = SEEN.get_or_init(Mutex::default);
    for warning in page_warnings(html) {
        let first = {
            let mut seen = seen.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            admit(&mut seen, page, warning.rule, &warning.snippet)
        };
        if first {
            tracing::warn!(
                target: "kxed::livecell",
                page = %page,
                rule = warning.rule.as_str(),
                snippet = %warning.snippet,
                "livecell page lint: {}",
                warning.message
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_page_rule_and_snippet_is_admitted_once() {
        let mut seen = HashSet::new();
        assert!(admit(&mut seen, "a", PageRule::NestedCard, "<div>"));
        assert!(!admit(&mut seen, "a", PageRule::NestedCard, "<div>"));
        assert!(admit(&mut seen, "a", PageRule::NestedCard, "<section>"));
        assert!(admit(&mut seen, "a", PageRule::HeadingSkip, "<div>"));
        assert!(admit(&mut seen, "b", PageRule::NestedCard, "<div>"));
    }

    #[test]
    fn seen_set_never_exceeds_its_limit() {
        let mut seen = HashSet::new();
        for n in 0..SEEN_LIMIT * 2 + 10 {
            admit(
                &mut seen,
                "a",
                PageRule::HeadingSkip,
                &format!("<h3 id=\"{n}\">"),
            );
            assert!(seen.len() <= SEEN_LIMIT);
        }
    }
}
