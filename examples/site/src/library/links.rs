//! 仓库路径与站内路由的换算，以及文档里相对链接的改写：收录的 Markdown 指向站内页面，其余文件指向 GitHub。

use std::collections::{HashMap, HashSet};

/// 拆成子页的文档里，每个标题 id 所在页面的路由；键是文档的仓库路径。
pub type Anchors = HashMap<String, HashMap<String, String>>;

/// 仓库路径到站内路由的对照：导航里的文档、示例 README 与站点生成的页面。
pub type Routes = HashMap<String, String>;

/// 示例 README 的路由。
pub fn example_route(name: &str) -> String {
    format!("/examples/{name}")
}

pub struct Linker<'a> {
    pub routes: &'a Routes,
    /// `routes` 里由站点生成页面的仓库路径：整页链接留在站内，带锚点的链接指向 GitHub 原文。
    pub generated: &'a HashSet<String>,
    pub repository: &'a str,
    pub anchors: &'a Anchors,
}

impl Linker<'_> {
    /// `from` 是当前文档的仓库路径，`current` 是正在渲染的页面路由（拆成子页的文档里是子页的路由）。
    pub fn link(&self, from: &str, current: &str, dest: &str) -> String {
        if let Some(id) = dest.strip_prefix('#') {
            return match self.anchors.get(from).and_then(|ids| ids.get(id)) {
                Some(route) if route != current => format!("{route}#{id}"),
                _ => dest.to_owned(),
            };
        }
        let Some((target, fragment)) = self.local(from, dest) else {
            return dest.to_owned();
        };
        let readme = match target.as_str() {
            "" => "README.md".to_owned(),
            dir => format!("{dir}/README.md"),
        };
        for candidate in [&target, &readme] {
            let whole_page = fragment.is_empty() || !self.generated.contains(candidate);
            if self.routes.contains_key(candidate) && whole_page {
                return self.published(candidate, &fragment);
            }
        }
        let target = if self.generated.contains(&readme) && !fragment.is_empty() {
            readme
        } else {
            target
        };
        let file = target
            .rsplit('/')
            .next()
            .is_some_and(|name| name.contains('.'));
        let kind = if file && !dest.split('#').next().unwrap_or_default().ends_with('/') {
            "blob"
        } else {
            "tree"
        };
        format!("{}/{kind}/main/{target}{fragment}", self.repository)
    }

    /// 已发布文档的路由；文档拆成子页时，带锚点的链接指向标题所在的那一页。
    fn published(&self, target: &str, fragment: &str) -> String {
        let id = fragment.strip_prefix('#').unwrap_or_default();
        let route = self
            .anchors
            .get(target)
            .and_then(|ids| ids.get(id))
            .or_else(|| self.routes.get(target))
            .map_or("/docs", String::as_str);
        format!("{route}{fragment}")
    }

    /// 品牌目录与 `docs/images/` 的图片编进 binary、由站点同源提供（满足 CSP `img-src 'self'`），其余仓库图片取 GitHub 原始文件。
    pub fn image(&self, from: &str, dest: &str) -> String {
        match self.local(from, dest) {
            Some((target, _)) => {
                if let Some(file) = target.strip_prefix("docs/brand/") {
                    if !file.contains('/') {
                        return format!("/brand/{file}");
                    }
                }
                match target.strip_prefix("docs/images/") {
                    Some(file) => format!("/images/{file}"),
                    None => format!("{}/raw/main/{target}", self.repository),
                }
            }
            None => dest.to_owned(),
        }
    }

    /// 相对链接解析成仓库路径与片段；外链、纯片段与越出仓库的路径返回 `None`。
    fn local(&self, from: &str, dest: &str) -> Option<(String, String)> {
        if dest.is_empty() || dest.starts_with('#') || dest.starts_with("//") || has_scheme(dest) {
            return None;
        }
        let (target, fragment) = match dest.split_once('#') {
            Some((target, fragment)) => (target, format!("#{fragment}")),
            None => (dest, String::new()),
        };
        let base = from.rsplit_once('/').map_or("", |(dir, _)| dir);
        let joined = match target.strip_prefix('/') {
            Some(absolute) => absolute.to_owned(),
            None if base.is_empty() => target.to_owned(),
            None => format!("{base}/{target}"),
        };
        Some((normalize(&joined)?, fragment))
    }
}

/// 请求路径里的百分号编码还原成文本：子页路由用标题 id，含中文，浏览器会把它编码后再发出。
pub fn decode_path(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let hex = |offset: usize| {
            bytes
                .get(index + offset)
                .and_then(|byte| char::from(*byte).to_digit(16))
        };
        match (bytes[index], hex(1), hex(2)) {
            (b'%', Some(high), Some(low)) => {
                decoded.push((high * 16 + low) as u8);
                index += 3;
            }
            (byte, _, _) => {
                decoded.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8(decoded).unwrap_or_else(|_| path.to_owned())
}

fn has_scheme(dest: &str) -> bool {
    dest.split_once(':').is_some_and(|(scheme, _)| {
        !scheme.is_empty()
            && scheme
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || "+-.".contains(character))
    })
}

fn normalize(path: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::{decode_path, Anchors, Linker, Routes};
    use std::collections::HashSet;

    fn routes(pairs: &[(&str, &str)]) -> Routes {
        pairs
            .iter()
            .map(|(path, route)| ((*path).to_owned(), (*route).to_owned()))
            .collect()
    }

    #[test]
    fn relative_links_become_site_routes_or_github_addresses() {
        let routes = routes(&[
            ("docs/guide/08-config.md", "/docs/guide/config"),
            ("plugins/auth/README.md", "/docs/reference/auth"),
            ("README.md", "/docs"),
        ]);
        let anchors = Anchors::new();
        let generated: HashSet<String> = ["README.md".to_owned()].into();
        let linker = Linker {
            routes: &routes,
            generated: &generated,
            repository: "https://github.com/o/r",
            anchors: &anchors,
        };
        let from = "docs/guide/01-start.md";
        let link = |dest: &str| linker.link(from, "/docs/guide/01-start", dest);
        assert_eq!(link("08-config.md#验证"), "/docs/guide/config#验证");
        assert_eq!(link("../../plugins/auth/"), "/docs/reference/auth");
        assert_eq!(link("../../"), "/docs");
        assert_eq!(
            link("../../README.md#多进程与数据"),
            "https://github.com/o/r/blob/main/README.md#多进程与数据",
            "a generated page has no such anchor, so the section is read on GitHub"
        );
        assert_eq!(
            link("../../examples/hello/src/main.rs#L3"),
            "https://github.com/o/r/blob/main/examples/hello/src/main.rs#L3"
        );
        assert_eq!(
            link("../../deploy/compose/"),
            "https://github.com/o/r/tree/main/deploy/compose"
        );
        assert_eq!(link("https://example.com/a.md"), "https://example.com/a.md");
        assert_eq!(link("#top"), "#top");
        assert_eq!(link("../../../outside.md"), "../../../outside.md");
    }

    #[test]
    fn images_come_from_the_site_or_github() {
        let routes = Routes::new();
        let anchors = Anchors::new();
        let generated = HashSet::new();
        let linker = Linker {
            routes: &routes,
            generated: &generated,
            repository: "https://github.com/o/r",
            anchors: &anchors,
        };
        assert_eq!(
            linker.image("plugins/x/README.md", "docs/a.png"),
            "https://github.com/o/r/raw/main/plugins/x/docs/a.png"
        );
        assert_eq!(
            linker.image("README.md", "docs/brand/banner-light.svg"),
            "/brand/banner-light.svg"
        );
        assert_eq!(
            linker.image("docs/guide/01-start.md", "../images/model.svg"),
            "/images/model.svg"
        );
        assert_eq!(
            linker.image("README.md", "https://img.shields.io/x.svg"),
            "https://img.shields.io/x.svg"
        );
    }

    #[test]
    fn anchors_in_a_split_document_point_at_the_page_holding_the_heading() {
        let routes = routes(&[
            ("docs/big.md", "/docs/big"),
            ("docs/guide/01-start.md", "/docs/guide/start"),
        ]);
        let mut anchors = Anchors::new();
        anchors.insert(
            "docs/big.md".into(),
            [("表格", "/docs/big/表格"), ("总览", "/docs/big")]
                .map(|(id, route)| (id.to_owned(), route.to_owned()))
                .into(),
        );
        let generated = HashSet::new();
        let linker = Linker {
            routes: &routes,
            generated: &generated,
            repository: "https://github.com/o/r",
            anchors: &anchors,
        };
        let from = "docs/big.md";
        assert_eq!(
            linker.link(
                "docs/guide/01-start.md",
                "/docs/guide/01-start",
                "../big.md#表格"
            ),
            "/docs/big/表格#表格"
        );
        assert_eq!(
            linker.link(from, "/docs/big", "#表格"),
            "/docs/big/表格#表格"
        );
        assert_eq!(linker.link(from, "/docs/big/表格", "#表格"), "#表格");
        assert_eq!(linker.link(from, "/docs/big", "#总览"), "#总览");
        assert_eq!(
            linker.link(
                "docs/guide/01-start.md",
                "/docs/guide/01-start",
                "../big.md"
            ),
            "/docs/big"
        );
    }

    #[test]
    fn request_paths_are_decoded_before_the_route_lookup() {
        assert_eq!(
            decode_path("/docs/big/%E8%A1%A8%E6%A0%BC"),
            "/docs/big/表格"
        );
        assert_eq!(decode_path("/docs/a%2"), "/docs/a%2");
        assert_eq!(decode_path("/docs/plain"), "/docs/plain");
    }
}
