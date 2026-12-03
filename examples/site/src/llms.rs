//! 面向 AI 编码代理与生成式检索的文档入口：基于 `kxed::http::seo::{LlmsTxt, EtaggedMarkdown}` 构建 `/llms.txt` 与 `/llms-full.txt`，
//! 自动输出 `text/markdown; charset=utf-8`、blake3 弱 `ETag` 与 `If-None-Match` 304 协商。

use crate::library::{Doc, Library};
use crate::seo::ORIGIN;
use kxed::axum::http::{HeaderMap, HeaderValue};
use kxed::axum::response::Response;
use kxed::http::seo::{EtaggedMarkdown, LlmsLink, LlmsSection, LlmsTxt};
use kxed::http::Router;
use kxed::prelude::*;
use std::sync::Arc;

const CACHE_HOUR: &str = "public, max-age=3600";

pub fn routes(router: &mut Router, library: &Library) {
    let builder = build_llms(library);
    let index = Arc::new(
        EtaggedMarkdown::new(builder.render()).cache_control(HeaderValue::from_static(CACHE_HOUR)),
    );
    let full = Arc::new(
        EtaggedMarkdown::new(builder.llms_full_txt())
            .cache_control(HeaderValue::from_static(CACHE_HOUR)),
    );
    router
        .route(
            "/llms.txt",
            get(move |headers: HeaderMap| serve_markdown(headers, Arc::clone(&index))),
        )
        .route(
            "/llms-full.txt",
            get(move |headers: HeaderMap| serve_markdown(headers, Arc::clone(&full))),
        );
}

async fn serve_markdown(headers: HeaderMap, body: Arc<EtaggedMarkdown>) -> Response {
    (*body).clone().into_response_for(&headers)
}

pub fn build_llms(library: &Library) -> LlmsTxt {
    let mut llms = LlmsTxt::new("kxed")
        .summary(
            "开箱即用的单二进制全栈同构 Rust 后端框架：把类型化接口契约（#[query] / #[mutation] / #[subscription]）、SeaORM 关系数据库、认证授权、持久任务队列（Task / Cron）、领域事件（Event）、单实例有状态实体（Resident）、PHP/Blade 风格多语言模板 SSR、SPA 首屏 <head> 注入与纯 Rust 服务端驱动界面（Livecell / SDUI / Fly）收进同一个可执行文件，从 N=1 单机开发到 N>1 多机集群零改代码。",
        )
        .meta(
            "当前版本",
            crate::layout::version_badge(env!("CARGO_PKG_VERSION")),
        )
        .meta(
            "完整单文件文档语料",
            format!("[llms-full.txt]({ORIGIN}/llms-full.txt)"),
        )
        .meta("源码仓库", &library.repository)
        .meta(
            "Markdown 协商",
            "任意文档路由支持 `Accept: text/markdown` 或追加 `.md` 后缀直出干净 Markdown。",
        )
        .meta(
            "本地 AI 自省命令",
            "在任意 kxed 工程运行 `cargo run -- ai describe --json` 导出全量契约图谱，运行 `cargo run -- ai create` 生成按项目启用 feature 裁剪的 `AGENTS.md`。",
        );

    let conventions = LlmsSection::new("核心编码约定")
        .link(
            "Procedure 契约优先",
            format!("{ORIGIN}/docs/guide/procedures"),
            Some("业务接口优先声明 `#[query]`、`#[mutation]`、`#[subscription]`，同时暴露 REST、`/_rpc/{name}`、OpenAPI 与 MCP。"),
        )
        .link(
            "内置参数校验",
            format!("{ORIGIN}/docs/guide/procedures"),
            Some("直接使用 `use kxed::prelude::*;` 导出的 `#[derive(Validate)]`，未标 `#[garde(..)]` 的字段默认放行。"),
        )
        .link(
            "默认鉴权与策略防线",
            format!("{ORIGIN}/docs/guide/auth"),
            Some("对外 Procedure 默认要求登录；公开接口显式标 `public`，单条记录鉴权使用 `Found<Entity>` 配合 `can = \"action\"`。"),
        )
        .link(
            "强类型配置与离线预检",
            format!("{ORIGIN}/docs/guide/config"),
            Some("通过 `#[derive(Deserialize, ConfigSection)]` 与 `ctx.config::<T>()?` 读取配置，改后运行 `cargo run -- config check`。"),
        );
    llms.push_section(conventions);

    for section in library.sections() {
        let mut group_section = LlmsSection::new(&section.title);
        for (_, docs) in library.tree(section) {
            for doc in docs.iter().filter(|doc| !doc.is_part()) {
                group_section.push_link(doc_link(doc));
            }
        }
        if !group_section.links.is_empty() {
            llms.push_section(group_section);
        }
    }

    let mut examples = LlmsSection::new("可运行示例工程");
    for doc in library
        .pages()
        .iter()
        .filter(|doc| doc.section.is_none() && !doc.is_part())
    {
        examples.push_link(doc_link(doc));
    }
    if !examples.links.is_empty() {
        llms.push_section(examples);
    }

    for doc in library.pages().iter().filter(|doc| !doc.is_part()) {
        let body = format!(
            "url: {ORIGIN}{}\nmarkdown: {ORIGIN}{}.md\npath: {}\n\n{}",
            doc.route, doc.route, doc.path, doc.markdown
        );
        llms = llms.document(&doc.title, body);
    }

    llms
}

fn doc_link(doc: &Doc) -> LlmsLink {
    let mut link = LlmsLink::new(&doc.title, format!("{ORIGIN}{}", doc.route));
    let blurb = doc.blurb();
    if !blurb.is_empty() {
        link = link.description(blurb);
    }
    link
}

#[cfg(test)]
pub fn llms_txt(library: &Library) -> String {
    build_llms(library).render()
}

#[cfg(test)]
pub fn llms_full_txt(library: &Library) -> String {
    build_llms(library).llms_full_txt()
}

#[cfg(test)]
mod tests {
    use super::{llms_full_txt, llms_txt};
    use crate::seo::ORIGIN;
    use kxed::axum::http::header::{CONTENT_TYPE, ETAG, IF_NONE_MATCH};
    use kxed::axum::http::{HeaderMap, StatusCode};
    use kxed::http::seo::EtaggedMarkdown;

    #[test]
    fn llms_index_lists_every_root_document_and_points_to_full_corpus() {
        let library = crate::checked_in_site().library;
        let index = llms_txt(&library);
        assert!(index.starts_with("# kxed\n"));
        assert!(index.contains(&format!(
            "- 当前版本: {}",
            crate::layout::version_badge(env!("CARGO_PKG_VERSION"))
        )));
        assert!(index.contains(&format!("{ORIGIN}/llms-full.txt")));
        for doc in library.pages().iter().filter(|doc| !doc.is_part()) {
            let url = format!("{ORIGIN}{}", doc.route);
            assert!(index.contains(&url), "{url} is missing from /llms.txt");
        }
    }

    #[test]
    fn llms_full_strips_internal_html_comments_and_includes_procedures_guide() {
        let library = crate::checked_in_site().library;
        let full = llms_full_txt(&library);
        assert!(full.contains("path: docs/guide/02-procedures.md"));
        assert!(full.contains("#[query"));
        assert!(!full.contains("<!-- 不编译："));
    }

    #[test]
    fn llms_markdown_response_sets_content_type_etag_and_revalidates_304() {
        let library = crate::checked_in_site().library;
        let payload = EtaggedMarkdown::new(llms_txt(&library));
        let fresh = payload.clone().into_response_for(&HeaderMap::new());
        assert_eq!(fresh.status(), StatusCode::OK);
        assert_eq!(
            fresh.headers().get(CONTENT_TYPE).unwrap(),
            "text/markdown; charset=utf-8"
        );
        let etag = fresh.headers().get(ETAG).expect("etag header").clone();
        assert!(etag.to_str().unwrap().starts_with("W/\""));

        let mut req = HeaderMap::new();
        req.insert(IF_NONE_MATCH, etag);
        let cached = payload.into_response_for(&req);
        assert_eq!(cached.status(), StatusCode::NOT_MODIFIED);
    }
}
