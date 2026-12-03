//! 站点页脚：左侧品牌与一句话，右侧分栏列出常去的具体页面与项目入口（栏目导航已在顶栏，这里不重复），底部是许可与语言说明。

use crate::brand;
use crate::library::Library;
use kxed::plugins::livecell::elements::{
    HtmlA, HtmlDiv, HtmlFooter, HtmlH2, HtmlLi, HtmlNav, HtmlP, HtmlUl, ToHtml,
};
use kxed::plugins::livecell::sdui::Html;

/// 前两栏：栏名与站内文档的仓库路径，页面名取文档的一级标题，地址由导航决定。
const COLUMNS: [(&str, &[&str]); 2] = [
    (
        "上手",
        &[
            "docs/guide/01-start.md",
            "docs/guide/02-procedures.md",
            "docs/guide/05-database.md",
            "docs/guide/16-cluster.md",
        ],
    ),
    (
        "了解",
        &[
            "docs/MODEL.md",
            "docs/PROCEDURE.md",
            "docs/CONFIGURATION.md",
            "docs/GLOSSARY.md",
        ],
    ),
];

/// 页脚引用的全部文档，站点启动时核对它们都已发布：缺一篇就启动失败，不会悄悄少一个链接。
pub fn linked() -> impl Iterator<Item = &'static str> {
    COLUMNS.iter().flat_map(|(_, paths)| paths.iter().copied())
}

struct Link {
    label: String,
    href: String,
    /// 站内页面走 Livecell 换页，站外链接新开标签。
    external: bool,
}

/// 前两栏的站内链接，每个仓库路径对应一条；路径没发布时该栏短一条，由 [`linked`] 在启动时拦住。
fn documents(library: &Library) -> Vec<(&'static str, Vec<Link>)> {
    COLUMNS
        .iter()
        .map(|(title, paths)| {
            let links = paths
                .iter()
                .filter_map(|path| library.doc(library.route(path)?))
                .map(|doc| Link {
                    label: doc.title.clone(),
                    href: doc.route.clone(),
                    external: false,
                })
                .collect();
            (*title, links)
        })
        .collect()
}

pub fn footer(library: &Library) -> Html {
    let repository = &library.repository;
    let mut columns = documents(library);
    let external = |label: &str, href: String| Link {
        label: label.to_owned(),
        href,
        external: true,
    };
    columns.push((
        "项目",
        vec![
            Link {
                label: "案例与示例".to_owned(),
                href: "/examples".to_owned(),
                external: false,
            },
            Link {
                label: "插件".to_owned(),
                href: "/plugins".to_owned(),
                external: false,
            },
            external("GitHub", repository.clone()),
            external("更新日志", format!("{repository}/blob/main/CHANGELOG.md")),
            external("问题反馈", format!("{repository}/issues")),
        ],
    ));
    HtmlFooter::new()
        .class("site-footer")
        .child(
            HtmlDiv::new()
                .class("site-footer-inner")
                .child(
                    HtmlDiv::new()
                        .class("site-footer-about")
                        .child(brand::logo("site-footer-logo"))
                        .child(
                            HtmlP::new()
                                .class("site-footer-tagline")
                                .child(Html::text("用 Rust 写后端，从单机跑到集群。"))
                                .to_html(),
                        )
                        .child(
                            HtmlP::new()
                                .class("site-footer-tagline")
                                .child(
                                    HtmlA::new()
                                        .class("site-footer-link")
                                        .href(format!("{repository}/tree/main/examples/site"))
                                        .attr("rel", "noopener")
                                        .child(Html::text("本站用 kxed 与 Livecell 构建"))
                                        .to_html(),
                                )
                                .to_html(),
                        )
                        .to_html(),
                )
                .child(
                    HtmlNav::new()
                        .class("site-footer-nav")
                        .aria("label", "站点")
                        .children(
                            columns
                                .into_iter()
                                .map(|(title, links)| column(title, links)),
                        )
                        .to_html(),
                )
                .to_html(),
        )
        .child(
            HtmlP::new()
                .class("site-footer-legal")
                .child(Html::text(
                    "kxed 以 MIT OR Apache-2.0 许可发布 · 文档以简体中文编写，API、命令与术语保持英文",
                ))
                .to_html(),
        )
        .to_html()
}

fn column(title: &str, links: Vec<Link>) -> Html {
    let items = links.into_iter().map(|link| {
        let anchor = HtmlA::new()
            .class("site-footer-link")
            .href(link.href)
            .child(Html::text(&link.label));
        let anchor = if link.external {
            anchor.attr("rel", "noopener")
        } else {
            anchor.data("livecell-navigate", "")
        };
        HtmlLi::new().child(anchor.to_html()).to_html()
    });
    HtmlDiv::new()
        .class("site-footer-column")
        .child(
            HtmlH2::new()
                .class("site-footer-heading")
                .child(Html::text(title))
                .to_html(),
        )
        .child(
            HtmlUl::new()
                .class("site-footer-list")
                .children(items)
                .to_html(),
        )
        .to_html()
}

#[cfg(test)]
mod tests {
    use super::{documents, linked, COLUMNS};

    #[test]
    fn both_document_columns_list_every_page_they_name() {
        let site = crate::checked_in_site();
        for (title, links) in documents(&site.library) {
            let named = COLUMNS.iter().find(|(name, _)| *name == title);
            let expected = named.map(|(_, paths)| paths.len());
            assert_eq!(Some(links.len()), expected, "{title}");
        }
        for path in linked() {
            assert!(
                site.library.route(path).is_some(),
                "{path} is not published"
            );
        }
    }
}
