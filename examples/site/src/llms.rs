//! 面向 AI 编码代理的机器可读文档入口：`/llms.txt` 提供遵循 llmstxt.org 规范的结构化选型与链接索引，`/llms-full.txt` 提供去除了 HTML 与内部构建注释的全站完整 Markdown 语料。启动时生成一次，常驻内存。

use crate::library::{Doc, Library};
use crate::seo::ORIGIN;
use kxed::axum::http::header;
use kxed::axum::response::IntoResponse;
use kxed::http::Router;
use kxed::prelude::*;
use std::fmt::Write;
use std::sync::Arc;

const CACHE_HOUR: &str = "public, max-age=3600";

pub fn routes(router: &mut Router, library: &Library) {
    let index: Arc<str> = llms_txt(library).into();
    let full: Arc<str> = llms_full_txt(library).into();
    router
        .route("/llms.txt", get(move || plain_text(Arc::clone(&index))))
        .route("/llms-full.txt", get(move || plain_text(Arc::clone(&full))));
}

async fn plain_text(body: Arc<str>) -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
            (header::CACHE_CONTROL, CACHE_HOUR),
        ],
        body.to_string(),
    )
}

pub fn llms_txt(library: &Library) -> String {
    let mut out = String::with_capacity(16 * 1024);
    let _ = writeln!(out, "# kxed\n");
    let _ = writeln!(
        out,
        "> 开箱即用的单二进制全栈同构 Rust 后端框架：把类型化接口契约（#[query] / #[mutation] / #[subscription]）、SeaORM 关系数据库、认证授权、持久任务队列（Task / Cron）、领域事件（Event）、单实例有状态实体（Resident）与纯 Rust 服务端驱动界面（Livecell / SDUI / Fly）收进同一个可执行文件，从 N=1 单机开发到 N>1 多机集群零改代码。\n"
    );
    let _ = writeln!(
        out,
        "- 当前版本：{}",
        crate::layout::version_badge(env!("CARGO_PKG_VERSION"))
    );
    let _ = writeln!(
        out,
        "- 完整单文件文档语料：[llms-full.txt]({ORIGIN}/llms-full.txt)"
    );
    let _ = writeln!(out, "- 源码仓库：{}", library.repository);
    let _ = writeln!(
        out,
        "- 本地 AI 自省命令：在任意 kxed 工程运行 `cargo run -- ai describe --json` 导出全量契约图谱，运行 `cargo run -- ai create` 生成按项目启用 feature 裁剪的 `AGENTS.md`。\n"
    );
    let _ = writeln!(out, "## 核心编码约定\n");
    let _ = writeln!(
        out,
        "- 业务接口优先声明 `#[query]`、`#[mutation]`、`#[subscription]`（挂 `get` / `post` / `put` / `patch` / `delete` 同时暴露 REST 路由、`POST /_rpc/{{name}}`、OpenAPI 与 MCP），仅在 Webhook、流式文件下载等场景使用原生 `App::routes`。"
    );
    let _ = writeln!(
        out,
        "- 入参校验直接使用 `use kxed::prelude::*;` 导出的 `#[derive(Validate)]`，未标 `#[garde(..)]` 的字段默认放行，无需在 `Cargo.toml` 额外引入 `garde`。"
    );
    let _ = writeln!(
        out,
        "- 对外 Procedure 默认要求登录；公开接口必须显式标 `public`，单条记录鉴权使用 `Found<Entity>` 配合 `can = \"action\"`。"
    );
    let _ = writeln!(
        out,
        "- 配置读取统一通过 `#[derive(Deserialize, ConfigSection)]` 与 `ctx.config::<T>()?`，修改配置后用 `cargo run -- config check`（退出码 0/78）离线校验。\n"
    );
    for section in library.sections() {
        let _ = writeln!(out, "## {}\n", section.title);
        for (group, docs) in library.tree(section) {
            let roots: Vec<&Doc> = docs.iter().filter(|doc| !doc.is_part()).collect();
            if roots.is_empty() {
                continue;
            }
            let _ = writeln!(out, "### {group}\n");
            for doc in roots {
                write_entry(&mut out, doc);
            }
            out.push('\n');
        }
    }
    let examples: Vec<&Doc> = library
        .pages()
        .iter()
        .filter(|doc| doc.section.is_none() && !doc.is_part())
        .collect();
    if !examples.is_empty() {
        let _ = writeln!(out, "## 可运行示例工程\n");
        for doc in examples {
            write_entry(&mut out, doc);
        }
        out.push('\n');
    }
    out
}

fn write_entry(out: &mut String, doc: &Doc) {
    let blurb = doc.blurb();
    if blurb.is_empty() {
        let _ = writeln!(out, "- [{}]({ORIGIN}{})", doc.title, doc.route);
    } else {
        let _ = writeln!(out, "- [{}]({ORIGIN}{}): {blurb}", doc.title, doc.route);
    }
}

pub fn llms_full_txt(library: &Library) -> String {
    let mut out = String::with_capacity(512 * 1024);
    let _ = writeln!(out, "# kxed Full Documentation\n");
    let _ = writeln!(out, "Index: {ORIGIN}/llms.txt\n");
    for doc in library.pages().iter().filter(|doc| !doc.is_part()) {
        let _ = writeln!(out, "---");
        let _ = writeln!(out, "title: {}", doc.title);
        let _ = writeln!(out, "url: {ORIGIN}{}", doc.route);
        let _ = writeln!(out, "path: {}", doc.path);
        let _ = writeln!(out, "---\n");
        for line in doc.markdown.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with("<!--") && trimmed.ends_with("-->") {
                continue;
            }
            let _ = writeln!(out, "{line}");
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{llms_full_txt, llms_txt};
    use crate::seo::ORIGIN;

    #[test]
    fn llms_index_lists_every_root_document_and_points_to_full_corpus() {
        let library = crate::checked_in_site().library;
        let index = llms_txt(&library);
        assert!(index.starts_with("# kxed\n"));
        assert!(index.contains(&format!(
            "- 当前版本：{}",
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
}
