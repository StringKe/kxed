//! 仓库文件路径推导路径及标题锚点子页路径到现行短名路由的 301 映射计算。

use super::render::Part;

/// 按仓库文件路径直接推导的默认路由：根 README 对应 `/docs`，`examples/<name>/README.md` 对应示例页，其余 README 取所在目录并省去 `docs/` 前缀。
pub fn legacy_route(path: &str) -> String {
    let stem = path.strip_suffix(".md").unwrap_or(path);
    if stem == "README" {
        return "/docs".to_owned();
    }
    if stem == "examples/README" {
        return "/examples".to_owned();
    }
    if let Some(name) = stem
        .strip_prefix("examples/")
        .and_then(|rest| rest.strip_suffix("/README"))
    {
        if !name.contains('/') {
            return format!("/examples/{name}");
        }
    }
    let stem = match stem.rsplit_once('/') {
        Some((dir, "README")) => dir,
        _ => stem,
    };
    let stem = if stem == "docs" {
        ""
    } else {
        stem.strip_prefix("docs/").unwrap_or(stem)
    };
    if stem.is_empty() {
        "/docs".to_owned()
    } else {
        format!("/docs/{stem}")
    }
}

/// 拆分子页文档中，以标题锚点 id 作为末段的路径（整篇现行路由及文件推导路由作前缀）与现行短名子页路由的映射；`id` 与 `slug` 相同时无需映射。
pub fn part_moves(old: Option<&str>, route: &str, part: &Part) -> Vec<(String, String)> {
    if part.id == part.slug {
        return Vec::new();
    }
    let target = format!("{route}/{}", part.slug);
    [Some(route), old]
        .into_iter()
        .flatten()
        .map(|prefix| (format!("{prefix}/{}", part.id), target.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{legacy_route, part_moves};
    use crate::library::render::{Chunk, Part};

    #[test]
    fn legacy_routes_keep_the_address_scheme_the_old_links_used() {
        assert_eq!(legacy_route("docs/guide/README.md"), "/docs/guide");
        assert_eq!(
            legacy_route("docs/guide/01-start.md"),
            "/docs/guide/01-start"
        );
        assert_eq!(legacy_route("docs/MODEL.md"), "/docs/MODEL");
        assert_eq!(legacy_route("README.md"), "/docs");
        assert_eq!(legacy_route("plugins/auth/README.md"), "/docs/plugins/auth");
        assert_eq!(
            legacy_route("plugins/auth/docs/AUTH.md"),
            "/docs/plugins/auth/docs/AUTH"
        );
        assert_eq!(legacy_route("examples/README.md"), "/examples");
        assert_eq!(legacy_route("examples/hello/README.md"), "/examples/hello");
    }

    #[test]
    fn a_renamed_sub_page_keeps_both_of_its_older_addresses() {
        let part = |id: &str, slug: &str| Part {
            id: id.to_owned(),
            slug: slug.to_owned(),
            title: String::new(),
            chunk: Chunk::default(),
        };
        let moves = part_moves(
            Some("/docs/SPEC"),
            "/docs/reference/spec",
            &part("10-n1n1-和进程能力", "processes"),
        );
        assert_eq!(
            moves,
            [
                (
                    "/docs/reference/spec/10-n1n1-和进程能力".to_owned(),
                    "/docs/reference/spec/processes".to_owned()
                ),
                (
                    "/docs/SPEC/10-n1n1-和进程能力".to_owned(),
                    "/docs/reference/spec/processes".to_owned()
                ),
            ]
        );
        assert!(part_moves(None, "/docs/a", &part("panel", "panel")).is_empty());
    }
}
