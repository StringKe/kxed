//! 失败页的出路：列表终局失败回上一级，表格读取失败就地重试，详情与编辑出错时不画页头、状态标题只在结果页出现，关联页的父记录无效时回父资源列表，请求无效的标题是短状态名。

use super::pages::runtime_for;
use super::support::Notes;
use crate::fly::resource::feedback::failure_view;
use crate::fly::{RelationPages, ResourceAccess, ResourceError, ResourceErrorKind, ResourceRoutes};
use crate::sdui::{
    ComponentEvent, Effect, EventCtx, LiveComponent, LiveResult, LivecellRuntime, Locale, MountCtx,
    RenderCtx, RenderSsr, SchemaRender, ServerMessage, Viewer,
};

const RELOAD: &str = "$table.notes.$reload";

fn morphs(reply: &ServerMessage) -> String {
    reply
        .effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html.as_str()),
            _ => None,
        })
        .collect()
}

fn heading(html: &str) -> String {
    let clean = crate::fly::strip_kx_anchors(html);
    let open = "<h1 class=\"kxed-resource-page-heading\">";
    let start = clean.find(open).expect("page heading") + open.len();
    let end = start + clean[start..].find("</h1>").expect("heading end");
    clean[start..end].to_owned()
}

#[tokio::test]
async fn a_denied_top_level_list_offers_the_way_back_home() {
    let notes = Notes::seed();
    notes.set_access(ResourceAccess::none());
    let runtime = runtime_for(&notes);
    for query in [None, Some("notes_page=9"), Some("notes_s_title=abc")] {
        let mounted = runtime
            .mount("/notes", query, Viewer::anonymous())
            .await
            .unwrap();
        let html = mounted.html.as_str();
        assert!(html.contains("data-status=\"403\""), "{html}");
        let extra = &html[html.find("kxed-result-extra").expect("result actions")..];
        assert!(
            extra.contains("href=\"/\"") && extra.contains("Back to home"),
            "{html}"
        );
        assert!(!extra.contains("Up one level"), "{html}");
        // 403 的唯一出路与 404 同为主按钮。
        assert!(extra.contains("kxed-color-primary"), "{html}");
        assert_eq!(heading(html), "Notes");
    }
}

#[tokio::test]
async fn a_retryable_table_failure_reloads_the_same_query_in_place() {
    let notes = Notes::seed();
    notes.fail_loads(1);
    let runtime = runtime_for(&notes);
    let mut page = runtime.test("/notes", Viewer::anonymous()).await.unwrap();
    page.assert_see("data-state=\"error\"")
        .assert_see(&format!("data-livecell-click=\"{RELOAD}\""))
        .assert_dont_see("First note");

    let reply = page.call(RELOAD, []).await.unwrap();
    let html = morphs(reply);
    assert!(html.contains("First note"), "{html}");
    assert!(!html.contains("data-state=\"error\""), "{html}");
    assert!(!html.contains(RELOAD), "{html}");
}

#[tokio::test]
async fn record_failures_show_the_status_only_in_the_result() {
    let notes = Notes::seed();
    for path in ["/notes/99", "/notes/99/edit"] {
        let html = runtime_for(&notes)
            .mount(path, None, Viewer::anonymous())
            .await
            .unwrap()
            .html;
        assert!(
            !html.contains("kxed-resource-page-heading"),
            "{path}: {html}"
        );
        assert_eq!(
            html.matches("Record not found").count(),
            1,
            "{path}: {html}"
        );
        assert!(html.contains("Back to Notes"), "{path}: {html}");
    }
}

#[tokio::test]
async fn a_malformed_owner_offers_the_owner_list() {
    let runtime = LivecellRuntime::default();
    RelationPages::new(
        ResourceRoutes::new("/projects/{project}/notes"),
        "project",
        |_: u64| Notes::seed(),
    )
    .register(&runtime)
    .unwrap();
    let html = runtime
        .mount("/projects/no-number/notes", None, Viewer::anonymous())
        .await
        .unwrap()
        .html;
    let extra = &html[html.find("kxed-result-extra").expect("result actions")..];
    assert!(
        extra.contains("href=\"/projects\"") && extra.contains("Up one level"),
        "{html}"
    );
}

#[tokio::test]
async fn a_denied_relation_list_still_offers_the_way_up_one_level() {
    let runtime = LivecellRuntime::default();
    RelationPages::new(
        ResourceRoutes::new("/projects/{project}/notes"),
        "project",
        |_: u64| {
            let notes = Notes::seed();
            notes.set_access(ResourceAccess::none());
            notes
        },
    )
    .register(&runtime)
    .unwrap();
    let html = runtime
        .mount("/projects/7/notes", None, Viewer::anonymous())
        .await
        .unwrap()
        .html;
    assert!(html.contains("data-status=\"403\""), "{html}");
    let extra = &html[html.find("kxed-result-extra").expect("result actions")..];
    assert!(
        extra.contains("href=\"/projects/7\"") && extra.contains("Up one level"),
        "{html}"
    );
    assert!(!extra.contains("Back to home"), "{html}");
}

fn text_of(html: &str, class: &str) -> String {
    let clean = crate::fly::strip_kx_anchors(html);
    let at = clean.find(&format!("class=\"{class}\"")).expect(class);
    let start = at + clean[at..].find('>').expect("tag end") + 1;
    let end = start + clean[start..].find('<').expect("text end");
    clean[start..end].to_owned()
}

/// 资源页终局失败时渲染的结果页，失败种类是请求无效。
struct InvalidProbe;

impl LiveComponent for InvalidProbe {
    async fn mount(&mut self, _: &mut MountCtx<'_>) -> LiveResult {
        Ok(())
    }

    async fn event(&mut self, _: ComponentEvent, _: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        let error = ResourceError::operation(ResourceErrorKind::Invalid);
        ctx.render(failure_view(&error, None, "/invalid".to_string(), false))
    }
}

/// 资源页读取失败时渲染的结果页，失败原文是后端报错。
struct FailedProbe;

impl LiveComponent for FailedProbe {
    async fn mount(&mut self, _: &mut MountCtx<'_>) -> LiveResult {
        Ok(())
    }

    async fn event(&mut self, _: ComponentEvent, _: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        let error = ResourceError::failed("sqlx::Error: pool timed out connecting to 10.0.0.1");
        ctx.render(failure_view(&error, None, "/failed".to_string(), false))
    }
}

/// 读取失败的结果页显示固定文案，后端报错原文不出现在页面上。
#[tokio::test]
async fn a_load_failure_shows_generic_copy_instead_of_the_backend_message() {
    let runtime = LivecellRuntime::default();
    runtime.page("/failed", || FailedProbe).unwrap();
    let catalog = crate::fly::i18n::catalog_builder().unwrap().build();
    let supported = catalog.locales();
    runtime.i18n(catalog, Locale::en(), supported).unwrap();
    for locale in ["en", "zh-CN", "hi"] {
        let html = runtime
            .mount_localized(
                "/failed",
                None,
                Viewer::anonymous(),
                None,
                Locale::parse(locale).unwrap(),
            )
            .await
            .unwrap()
            .html;
        assert!(
            !html.contains("sqlx") && !html.contains("10.0.0.1"),
            "{html}"
        );
        assert!(!text_of(&html, "kxed-result-subtitle").is_empty(), "{html}");
    }
}

/// 读取失败的结果页带请求编号与复制键，报障时能按编号查日志。
#[tokio::test]
async fn a_load_failure_shows_the_request_id_with_a_copy_button() {
    let runtime = LivecellRuntime::default();
    runtime.page("/failed", || FailedProbe).unwrap();
    let catalog = crate::fly::i18n::catalog_builder().unwrap().build();
    let supported = catalog.locales();
    runtime.i18n(catalog, Locale::en(), supported).unwrap();
    for id in [
        "req-fail-1".to_owned(),
        "r".to_owned(),
        "r".repeat(2),
        "r".repeat(8),
        "r".repeat(32),
        "r".repeat(64),
    ] {
        let html = runtime
            .mount(
                "/failed",
                None,
                Viewer::anonymous().with_request_id(id.clone()),
            )
            .await
            .unwrap()
            .html;
        let html = crate::fly::strip_kx_anchors(&html);
        assert!(html.contains("Request ID:"), "{html}");
        assert!(html.contains(&format!("<code>{id}</code>")), "{html}");
        assert!(
            html.contains(&format!("data-livecell-copy=\"{id}\"")),
            "{html}"
        );
    }
}

/// 请求无效的结果页标题是短状态名，整句建议只作说明，三种内置语言都如此。
#[tokio::test]
async fn an_invalid_request_titles_the_result_with_a_short_status() {
    let runtime = LivecellRuntime::default();
    runtime.page("/invalid", || InvalidProbe).unwrap();
    let catalog = crate::fly::i18n::catalog_builder().unwrap().build();
    let supported = catalog.locales();
    runtime.i18n(catalog, Locale::en(), supported).unwrap();
    for (locale, title, subtitle) in [
        (
            "en",
            "Invalid request",
            "This link or submission cannot be processed; go back and try again",
        ),
        (
            "zh-CN",
            "请求无效",
            "这个链接或提交的内容无法处理，请返回上一页重试",
        ),
    ] {
        let mounted = runtime
            .mount_localized(
                "/invalid",
                None,
                Viewer::anonymous(),
                None,
                Locale::parse(locale).unwrap(),
            )
            .await
            .unwrap();
        let html = mounted.html.as_str();
        assert_eq!(
            text_of(html, "kxed-result-title"),
            title,
            "{locale}: {html}"
        );
        assert_eq!(
            text_of(html, "kxed-result-subtitle"),
            subtitle,
            "{locale}: {html}"
        );
    }
}

#[tokio::test]
async fn a_denied_related_list_goes_up_to_the_owner_record() {
    let notes = Notes::seed();
    notes.set_access(ResourceAccess::none());
    let runtime = LivecellRuntime::default();
    RelationPages::new(
        ResourceRoutes::new("/projects/{project}/notes"),
        "project",
        move |_: u64| notes.clone(),
    )
    .register(&runtime)
    .unwrap();
    let html = runtime
        .mount("/projects/10/notes", None, Viewer::anonymous())
        .await
        .unwrap()
        .html;
    let extra = &html[html.find("kxed-result-extra").expect("result actions")..];
    assert!(extra.contains("href=\"/projects/10\""), "{html}");
}

#[tokio::test]
async fn denied_pages_return_403_while_not_found_returns_404_and_failed_stays_200() {
    let notes = Notes::seed();
    let runtime = runtime_for(&notes);

    // 列表级拒权 -> 首屏 HTTP 403
    notes.set_access(ResourceAccess::none());
    let list = runtime
        .mount("/notes", None, Viewer::anonymous())
        .await
        .unwrap();
    assert_eq!(list.chrome.status, Some(403));

    // 新建/详情/编辑记录级拒权 -> 首屏 HTTP 403
    notes.set_access(ResourceAccess::none().allow(crate::fly::ResourceOperation::List));
    for path in [
        "/notes/create",
        "/notes/1",
        "/notes/1/edit",
        "/notes/2",
        "/notes/2/edit",
    ] {
        let mounted = runtime
            .mount(path, None, Viewer::anonymous())
            .await
            .unwrap();
        assert_eq!(mounted.chrome.status, Some(403), "{path}");
        assert!(mounted.html.contains("data-status=\"403\""));
    }

    // 记录不存在（含他租户隔离） -> 首屏 HTTP 404，互不替代
    notes.set_access(ResourceAccess::all());
    for id in [3, 99, 256, u32::MAX as u64, u64::MAX] {
        for path in [format!("/notes/{id}"), format!("/notes/{id}/edit")] {
            let mounted = runtime
                .mount(&path, None, Viewer::anonymous())
                .await
                .unwrap();
            assert_eq!(mounted.chrome.status, Some(404), "{path}");
            assert!(mounted.html.contains("Record not found"));
            // 结果页外层没有页头，结论标题是整页唯一的 h1。
            assert_eq!(mounted.html.matches("<h1").count(), 1, "{path}");
            assert!(
                mounted.html.contains("<h1 class=\"kxed-result-title\""),
                "{path}"
            );
        }
    }

    assert_eq!(
        ResourceError::operation(ResourceErrorKind::Failed).page_status(),
        None
    );
}
