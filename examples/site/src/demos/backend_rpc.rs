//! Procedure：一个只读 query 全文搜站内文档，同时暴露标准 REST 路由与 `/_rpc/docs.search`。

use super::Demo;
use crate::live::{attach, Backend, Live, PageKey};
use kxed::plugins::livecell::elements::{HtmlDiv, HtmlP, HtmlSpan, ToHtml};
use kxed::plugins::livecell::sdui::*;
use kxed::prelude::*;
use kxed::serde_json::{json, to_string_pretty};

const FILE: &str = include_str!("backend_rpc.rs");

pub const DEMOS: &[Demo] = &[Demo::backend("rpc/docs-search", FILE, |backend| {
    ComponentBox::new(Search::new(backend))
})];

// demo: rpc/docs-search
#[derive(Serialize, Deserialize, Validate, ToSchema)]
struct SearchDocs {
    #[garde(length(chars, min = 1, max = 40))]
    query: String,
}

#[derive(Serialize, Deserialize, ToSchema)]
struct DocHit {
    title: String,
    route: String,
}

#[derive(Serialize, Deserialize, ToSchema)]
struct Found {
    hits: Vec<DocHit>,
}

/// 同时暴露 `GET /api/docs/search` 与 `POST /_rpc/docs.search`；`public` 允许未登录访问。
#[query(name = "docs.search", public, get = "/api/docs/search")]
async fn search_docs(ctx: &AppCtx, input: SearchDocs) -> Result<Found, AppErr> {
    let library = &ctx.require_state::<Live>()?.library;
    let hits = library
        .search(&input.query, 6)
        .into_iter()
        .map(|result| DocHit {
            title: result.title().to_owned(),
            route: result.url().to_owned(),
        })
        .collect();
    Ok(Found { hits })
}
// end

struct Search {
    backend: Backend,
    page: PageKey,
    query: String,
    /// 最近一次调用的请求与响应（或错误）JSON。
    exchange: Option<(String, String)>,
    notice: Option<String>,
}

impl Search {
    fn new(backend: &Backend) -> Self {
        Self {
            page: backend.live.page(),
            backend: backend.clone(),
            query: String::new(),
            exchange: None,
            notice: None,
        }
    }

    async fn run_query(&mut self, ctx: &mut EventCtx<'_>) -> LiveResult {
        self.notice = None;
        if let Err(refusal) = self.backend.live.searches.admit(self.page) {
            self.notice = Some(refusal.message());
            return Ok(());
        }
        let input = json!({ "query": self.query });
        let request = to_string_pretty(&input).unwrap_or_default();
        let response = match ctx.procedures()?.call("docs.search", input).await {
            Ok(output) => to_string_pretty(&output).unwrap_or_default(),
            Err(error) => format!("{{\"error\": \"{error}\"}}"),
        };
        self.exchange = Some((request, response));
        Ok(())
    }
}

impl LiveComponent for Search {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        match event.target.as_str() {
            "field:rpc_query" => {
                self.query = event.payload["value"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                Ok(())
            }
            "rpc_search" => self.run_query(ctx).await,
            "rpc_preset_query" => {
                self.query = "#[query]".to_owned();
                ctx.write_field("rpc_query", json!("#[query]"));
                self.run_query(ctx).await
            }
            "rpc_preset_task" => {
                self.query = "后台任务".to_owned();
                ctx.write_field("rpc_query", json!("后台任务"));
                self.run_query(ctx).await
            }
            "rpc_preset_invalid" => {
                self.query = String::new();
                ctx.write_field("rpc_query", json!(""));
                self.run_query(ctx).await
            }
            other => Err(LiveError::not_found(format!("unknown event {other}"))),
        }
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        let presets = HtmlDiv::new()
            .class("site-rpc-presets")
            .child(
                HtmlSpan::new()
                    .class("site-live-meta")
                    .child(Html::text("快捷试调："))
                    .to_html(),
            )
            .child(
                ctx.render(
                    Button::make("#[query]")
                        .action("rpc_preset_query")
                        .size(Size::Xs)
                        .outlined(),
                ),
            )
            .child(
                ctx.render(
                    Button::make("后台任务")
                        .action("rpc_preset_task")
                        .size(Size::Xs)
                        .outlined(),
                ),
            )
            .child(
                ctx.render(
                    Button::make("空串触发校验")
                        .action("rpc_preset_invalid")
                        .size(Size::Xs)
                        .outlined(),
                ),
            )
            .to_html();
        let form = HtmlDiv::new()
            .class("site-rpc-bar")
            .child(
                ctx.render(
                    TextInput::make("rpc_query")
                        .label("搜索关键词")
                        .placeholder("例如 #[query] 或 task")
                        .value(self.query.clone())
                        .live(),
                ),
            )
            .child(
                ctx.render(
                    Button::make("调用 docs.search")
                        .action("rpc_search")
                        .primary(),
                ),
            )
            .to_html();
        let exchange = match &self.exchange {
            Some((request, response)) => HtmlDiv::new()
                .class("site-rpc-exchange")
                .child(ctx.render(
                    Code::block(format!("POST /_rpc/docs.search\n{request}")).syntax("json"),
                ))
                .child(ctx.render(Code::block(response.clone()).syntax("json")))
                .to_html(),
            None => HtmlP::new()
                .class("site-live-empty")
                .child(Html::text(
                    "输入关键词或点上方快捷词，立即调用当前进程的 docs.search Procedure。",
                ))
                .to_html(),
        };
        let notice = self
            .notice
            .as_deref()
            .map(|text| ctx.render(Alert::warning(text)));
        Html::fragment([
            form,
            presets,
            notice.unwrap_or_default(),
            exchange,
            attach(),
        ])
    }
}

#[cfg(test)]
mod tests {
    use crate::demos::harness::booted;
    use kxed::plugins::livecell::Viewer;
    use kxed::serde_json::{json, Value};

    #[kxed::tokio::test(flavor = "multi_thread")]
    async fn the_query_searches_documents_over_rpc_and_rest_and_validates_bounds() {
        let site = booted().await;
        let found = site
            .app
            .post_json("/_rpc/docs.search", &json!({ "query": "#[query]" }))
            .await;
        found.assert_status(200);
        let body: Value = found.json();
        let hits = body["hits"].as_array().expect("hits");
        assert!(
            hits.iter()
                .any(|hit| hit["route"] == "/docs/guide/procedures"
                    || hit["route"] == "/docs/concepts/procedure"),
            "{body}"
        );

        let rest = site
            .app
            .get_json("/api/docs/search?query=%E5%90%8E%E5%8F%B0%E4%BB%BB%E5%8A%A1")
            .await;
        rest.assert_status(200);
        let rest_body: Value = rest.json();
        let rest_hits = rest_body["hits"].as_array().expect("rest hits");
        assert!(
            rest_hits
                .iter()
                .any(|hit| hit["route"] == "/docs/guide/tasks"),
            "{rest_body}"
        );

        site.app
            .post_json("/_rpc/docs.search", &json!({ "query": "" }))
            .await
            .assert_status(422);
        let long = "x".repeat(41);
        site.app
            .post_json("/_rpc/docs.search", &json!({ "query": long }))
            .await
            .assert_status(422);
        site.app.shutdown().await.expect("stops");
    }

    #[kxed::tokio::test(flavor = "multi_thread")]
    async fn the_page_shows_the_request_and_response_of_a_call() {
        let site = booted().await;
        let mut page = site
            .runtime
            .test("/docs/guide/procedures", Viewer::anonymous())
            .await
            .expect("mounts");
        page.set("field:rpc_query", "residents")
            .call("rpc_search", [])
            .await
            .expect("called");
        page.assert_see("POST /_rpc/docs.search");
        page.assert_see("/docs/guide/residents");
        site.app.shutdown().await.expect("stops");
    }
}
