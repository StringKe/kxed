use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::http::{protected, status};
use crate::livecell::fly::FlyAccounts;
use axum::response::{Html, IntoResponse, Response};
use kxed_livecell::fly::account::AccountPage;
use kxed_livecell::sdui::{PreEscaped, SchemaNode, SchemaRender};
use kxed_livecell::RenderSsr;

/// 登录后账户工作区统一外壳渲染：命中宿主 `PanelShellHandle` 时继承其框架与顶栏，
/// 无 Panel 或无权进入时平滑降级为同一套 `AppLayout` + `SubNavigation` 静态文档。
#[allow(clippy::too_many_arguments)]
pub(in crate::livecell::fly::http) async fn render_workspace_with_csrf(
    accounts: &FlyAccounts,
    words: &Words,
    viewer: &kxed_livecell::Viewer,
    return_to: Option<&str>,
    title: &str,
    section: status::AccountSection,
    page: AccountPage,
    csrf: &str,
    extra_styles: &[kxed_livecell::Style],
    impersonated_user: Option<&str>,
) -> Response {
    let kind = match section {
        status::AccountSection::Profile => crate::livecell::fly::AccountPageKind::Profile,
        status::AccountSection::Sessions => crate::livecell::fly::AccountPageKind::Sessions,
        status::AccountSection::Tokens => crate::livecell::fly::AccountPageKind::Tokens,
        status::AccountSection::Passkeys => crate::livecell::fly::AccountPageKind::Passkeys,
    };
    render_workspace_page_with_csrf(
        accounts,
        words,
        viewer,
        return_to,
        title,
        section,
        kind,
        page,
        csrf,
        extra_styles,
        impersonated_user,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(in crate::livecell::fly::http) async fn render_workspace_page_with_csrf(
    accounts: &FlyAccounts,
    words: &Words,
    viewer: &kxed_livecell::Viewer,
    return_to: Option<&str>,
    title: &str,
    section: status::AccountSection,
    kind: crate::livecell::fly::AccountPageKind,
    page: AccountPage,
    csrf: &str,
    extra_styles: &[kxed_livecell::Style],
    impersonated_user: Option<&str>,
) -> Response {
    let (page, pre_rendered, bypass_hooks) = match accounts
        .customize_page(
            kind,
            Some(viewer.clone()),
            words.locale().as_str(),
            csrf,
            return_to,
            page,
        )
        .await
    {
        crate::livecell::fly::customize::PreparedAccountPage::Page {
            page,
            pre_rendered,
            bypass_hooks,
        } => (*page, pre_rendered, bypass_hooks),
        crate::livecell::fly::customize::PreparedAccountPage::Response(response) => {
            return protected(response);
        }
    };
    let sub_nav = status::account_sub_navigation(accounts, words, section, return_to);
    let route_path = crate::livecell::fly::customize::account_route_path(accounts.base(), kind);
    let ambient = kxed_livecell::hooks::HookAmbient::new()
        .with_layout(kxed_livecell::hooks::HookLayoutKind::App)
        .with_account_page(kind)
        .with_route_path(&route_path)
        .with_return_path(return_to)
        .with_timezone(words.timezone());
    let runtime =
        kxed_livecell::hooks::RenderHookRuntime::new(accounts.sync_render_hooks(), ambient)
            .with_pre_rendered(&pre_rendered);
    let state = serde_json::Value::Null;
    let base_ctx = kxed_livecell::RenderCtx::new("kxed-account-panel", 0)
        .with_locale(words.language().locale(), words.language().catalog());
    let base_ctx = if bypass_hooks {
        base_ctx
    } else {
        base_ctx.with_hook_runtime(runtime)
    };
    let ctx = base_ctx.with_schema(&state, viewer, kxed_livecell::RenderOperation::Direct);
    let body = status::RenderedFragment::render(|sink| {
        if bypass_hooks {
            page.render_panel_body(csrf, sink);
        } else {
            page.render_panel_body_with_ctx(csrf, &ctx, accounts.base(), sink);
        }
    });
    let mut styles = Vec::with_capacity(extra_styles.len() + 1);
    styles.push(kxed_livecell::fly::ADMIN_STYLE);
    styles.extend_from_slice(extra_styles);

    let fallback_href = return_to
        .and_then(|path| accounts.return_path(path))
        .unwrap_or_else(|| accounts.home(viewer.tenant()));
    let back_label = words.t("fly-account-back-to-panel");

    if let Some(shell) = accounts.resolve_panel_shell(return_to) {
        if let Some(params) = shell.bound_params(viewer) {
            let visit = kxed_livecell::fly::FrameVisit {
                viewer: viewer.clone(),
                active_path: None,
                params,
                language: words.language().clone(),
                return_to: fallback_href.clone(),
            };
            match (shell.framer)(visit).await {
                Ok(Some(frame)) => {
                    let rendered = frame.render_app_page(
                        words.language(),
                        Some(title),
                        Some(&sub_nav),
                        Some((&back_label, &fallback_href)),
                        words.timezone(),
                        body,
                    );
                    let html = words.render_panel_document(title, rendered, true, &styles);
                    return protected(Html(html).into_response());
                }
                Ok(None) => {
                    tracing::debug!(
                        target: "kxed::livecell",
                        panel = %shell.id,
                        "account workspace fell back to standalone layout: host panel denied access"
                    );
                }
                Err(error) => {
                    tracing::warn!(
                        target: "kxed::livecell",
                        panel = %shell.id,
                        %error,
                        "account workspace fell back to standalone layout: host panel framer failed"
                    );
                }
            }
        }
    }

    // 无 Panel 纯账户场景或尚未进入任何 Panel 时的平滑降级：仍使用同一个 `AppLayout` + `SubNavigation`。
    let body = match impersonated_user {
        Some(user) => {
            let banner = kxed_livecell::sdui::Alert::warning(words.t_with(
                "fly-panel-impersonating",
                &[("user", kxed_livecell::MessageArg::from(user.to_owned()))],
            ))
            .banner()
            .actions([kxed_livecell::sdui::Link::make(
                words.t("fly-account-stop-impersonating-title"),
                accounts.path("stop-impersonating"),
            )
            .external()
            .button()]);
            status::RenderedFragment::render(|sink| {
                let inner = kxed_view::Lazy::new(|sink: &mut kxed_view::RenderSink<'_>| {
                    banner.render_to(sink);
                    body.render_to(sink);
                });
                sink.render(kxed_view::view! {
                    <div class="kxed-fly-impersonating">{inner}</div>
                });
            })
        }
        None => body,
    };

    let brand = if let Some(explicit) = accounts.account_brand() {
        kxed_livecell::sdui::Brand::make(words.t("fly-account-center-title"))
            .logo(PreEscaped(explicit.to_owned()))
            .hidden_name()
            .url(fallback_href.clone())
    } else if let Some(panel_brand) = accounts.effective_panel_brand(return_to) {
        panel_brand
    } else {
        kxed_livecell::sdui::Brand::make(words.t("fly-account-center-title"))
            .url(fallback_href.clone())
    };

    let mut layout = kxed_livecell::sdui::AppLayout::make()
        .brand(brand)
        .sub_navigation(sub_nav)
        .heading(title.to_owned())
        .child(SchemaNode::view(body));
    if let Some(launcher_url) = accounts
        .app_launcher_url()
        .and_then(|raw| crate::livecell::fly::session::expand_admin_url(&raw, viewer))
    {
        layout = layout.app_launcher(launcher_url, words.t("fly-app-launcher"));
    }
    if let Some(back_href) = return_to.and_then(|path| accounts.return_path(path)) {
        layout = layout.back_link(back_label, back_href);
    }
    let layout_rendered = status::RenderedFragment::render(|sink| {
        ctx.render(layout, sink);
    });
    let rendered = status::RenderedFragment::render(|sink| {
        let layout_view = kxed_view::Lazy::new(|sink: &mut kxed_view::RenderSink<'_>| {
            layout_rendered.render_to(sink);
        });
        sink.render(kxed_view::view! {
            <div class="kxed-fly">{layout_view}</div>
        });
    });
    let html = words.render_panel_document(title, rendered, true, &styles);
    protected(Html(html).into_response())
}
