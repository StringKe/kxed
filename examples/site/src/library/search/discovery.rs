use super::{Doc, Library};
use crate::catalog::Catalog;
use kxed::plugins::livecell::sdui::{
    GlobalSearchError, GlobalSearchSource, SearchQuery, SearchResult,
};
use std::sync::Arc;

pub struct SiteSearch {
    library: Arc<Library>,
    catalog: Arc<Catalog>,
}

impl SiteSearch {
    pub fn new(library: Arc<Library>, catalog: Arc<Catalog>) -> Self {
        Self { library, catalog }
    }
}

impl GlobalSearchSource for SiteSearch {
    async fn search(&self, query: &SearchQuery) -> Result<Vec<SearchResult>, GlobalSearchError> {
        Ok(self.library.search_with_catalog(
            query.term(),
            query.limit(),
            Some(self.catalog.as_ref()),
        ))
    }
}

const SHORTCUTS: &[(&[&str], &[&str])] = &[
    (
        &["集群扩容", "扩容", "横向扩容", "从单机到集群"],
        &["docs/SCALING.md", "docs/guide/16-cluster.md"],
    ),
    (
        &["登录", "账号登录", "账户登录"],
        &[
            "docs/guide/07-auth.md",
            "crates/plugins/docs/AUTH-README.md",
            "docs/guide/08-accounts.md",
        ],
    ),
    (&["验证码", "一次性验证码"], &["crates/plugins/docs/OTP.md"]),
    (
        &["jwt"],
        &["crates/plugins/docs/AUTH.md", "docs/guide/07-auth.md"],
    ),
    (
        &["accountapiplugin"],
        &["crates/plugins/docs/AUTH-README.md"],
    ),
    (
        &["fly"],
        &[
            "crates/livecell/docs/FLY.md",
            "crates/livecell/docs/FLY-GUIDE.md",
        ],
    ),
    (&["mcp", "mcpplugin"], &["crates/plugins/docs/RPC-MCP.md"]),
];

pub(super) fn direct(library: &Library, query: &str) -> Vec<SearchResult> {
    let quick_start = library
        .quick_start()
        .filter(|_| matches!(query, "快速开始" | "快速上手"))
        .into_iter()
        .flat_map(|path| &path.steps)
        .filter_map(|(route, _)| library.doc(route));
    let aliases = SHORTCUTS
        .iter()
        .find(|(terms, _)| terms.contains(&query))
        .into_iter()
        .flat_map(|(_, paths)| paths.iter())
        .filter_map(|path| library.doc(library.route(path)?));
    let feature = library
        .pages()
        .iter()
        .filter(|doc| doc.features.iter().any(|feature| feature == query));
    let plugin = plugin_query(query);
    let identifiers = library.pages().iter().filter(|doc| {
        plugin
            .as_ref()
            .is_some_and(|plugin| plugin_identifier(doc, plugin))
    });
    quick_start
        .chain(aliases)
        .chain(feature)
        .chain(identifiers)
        .map(result)
        .collect()
}

fn result(doc: &Doc) -> SearchResult {
    SearchResult::new(doc.display_title(), &doc.route)
        .description(doc.description())
        .group(&doc.trail)
}

fn plugin_identifier(doc: &Doc, identifier: &str) -> bool {
    let Some(feature) = doc.features.first() else {
        return false;
    };
    let slug = doc.route.rsplit('/').next().unwrap_or_default();
    let slug = slug.strip_suffix("-plugin").unwrap_or(slug);
    [feature.as_str(), slug]
        .into_iter()
        .any(|name| compact_identifier(name) == identifier)
}

fn compact_identifier(name: &str) -> String {
    name.chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .collect()
}

fn plugin_query(query: &str) -> Option<String> {
    let name = query.rsplit("::").next()?;
    let name = name.strip_suffix("plugin").unwrap_or(name);
    (!name.is_empty()
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_'))
    .then(|| compact_identifier(name))
    .filter(|identifier| !identifier.is_empty())
}

#[cfg(test)]
mod tests {
    #[test]
    fn direct_queries_find_the_published_guide_or_plugin_before_prose() {
        let site = crate::checked_in_site();
        for (query, route) in [
            ("集群扩容", "/docs/operations/scaling"),
            ("快速上手", "/docs/guide/start"),
            ("验证码", "/docs/reference/otp"),
            ("OTP", "/docs/reference/otp"),
            ("SeaORM", "/docs/reference/seaorm"),
            ("CachePlugin", "/docs/reference/cache"),
            ("kxed::plugins::otp::OtpPlugin", "/docs/reference/otp"),
            ("livecell-fly", "/docs/reference/livecell-plugin"),
        ] {
            let found = site.library.search(query, 10);
            assert_eq!(
                found.first().map(|result| result.url()),
                Some(route),
                "{query}"
            );
            assert_eq!(
                found.iter().filter(|result| result.url() == route).count(),
                1
            );
        }
    }

    #[test]
    fn the_site_search_matches_the_titles_shown_in_the_example_catalog() {
        let site = crate::checked_in_site();
        let example = site
            .catalog
            .get("procedure-cluster")
            .expect("featured case");
        for query in [example.title.as_str(), example.name.as_str()] {
            let found = site
                .library
                .search_with_catalog(query, 10, Some(&site.catalog));
            let first = found.first().expect("search result");
            assert_eq!(first.url(), "/examples/procedure-cluster");
            assert_eq!(first.title(), example.title);
            assert_eq!(
                first.group_name(),
                Some(format!("示例 · {}", example.category).as_str())
            );
        }
    }

    #[test]
    fn shortcuts_only_return_pages_published_in_the_navigation() {
        let library = super::Library::build(
            vec![
                ("docs/SCALING.md".into(), "# 扩容指南\n".into()),
                ("docs/guide/16-cluster.md".into(), "# 多实例集群\n".into()),
            ],
            &crate::library::nav(&[(
                "教程",
                &[("集群", &[("docs/guide/16-cluster.md", "cluster")])],
            )]),
            "https://github.com/o/r".into(),
        );
        let search = library.search("集群扩容", 10);
        assert_eq!(search.len(), 1);
        assert_eq!(search[0].url(), "/docs/s0/cluster");
    }
}
