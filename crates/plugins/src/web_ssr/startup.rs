use crate::web_ssr::admission::RenderAdmission;
use crate::web_ssr::config::{
    parse_anonymous_cache_control, validate_origin, LimitOverrides, WebSsrConfig,
};
use crate::web_ssr::cookie::SsrCookiePolicy;
use crate::web_ssr::csp::{resolve_csp_nonce_template, validate_csp_policy};
use crate::web_ssr::hook::{SsrContributor, SsrDocumentHook};
use crate::web_ssr::http::WebSsrState;
use crate::web_ssr::http_assets::collect_framework_auth_cookies;
use crate::web_ssr::runtime::{QuickJsSsrPool, SsrRuntime};
use crate::web_ssr::smoke::verify_dist_artifacts;
use kxed_core::plugin::{PluginError, PluginResult, PluginRun};
use parking_lot::RwLock;
use std::path::PathBuf;
use std::sync::atomic::AtomicU32;
use std::sync::Arc;

pub(crate) struct StartupInputs<'a> {
    pub dir: Option<&'a PathBuf>,
    pub origin: Option<&'a str>,
    pub limits: &'a LimitOverrides,
    pub cookie_policy: &'a SsrCookiePolicy,
    pub unrendered_routes: &'a [String],
    pub contributors: &'a [Arc<dyn SsrContributor>],
    pub document_hooks: &'a [Arc<dyn SsrDocumentHook>],
    pub dev_vite_client: Option<&'a str>,
    pub dev_vite_enabled: bool,
    pub csp_nonce_header: Option<bool>,
    pub csp_policy: Option<&'a str>,
    pub anonymous_cache_control: Option<&'a str>,
}

pub(crate) async fn build_runtime_and_state(
    ctx: &PluginRun,
    config: &WebSsrConfig,
    inputs: StartupInputs<'_>,
) -> PluginResult<(PathBuf, Arc<dyn SsrRuntime>, Arc<WebSsrState>)> {
    let dir = inputs
        .dir
        .cloned()
        .or_else(|| config.dir.clone())
        .ok_or_else(|| PluginError::config("web_ssr.dir must be configured"))?;
    let origin_raw = inputs
        .origin
        .or(config.origin.as_deref())
        .unwrap_or("http://127.0.0.1");
    let origin = validate_origin(origin_raw).map_err(|err| PluginError::config(err.to_string()))?;

    let verify_dir = dir.clone();
    let verified = tokio::task::spawn_blocking(move || verify_dist_artifacts(&verify_dir))
        .await
        .map_err(|err| PluginError::message(format!("web_ssr startup verify failed: {err}")))?
        .map_err(|err| PluginError::message(format!("web_ssr startup verify failed: {err}")))?;

    let resolved = config.resolve_limits(inputs.limits);
    let csp_policy = inputs
        .csp_policy
        .or(config.csp_policy.as_deref())
        .map(str::to_owned);
    if let Some(policy) = &csp_policy {
        validate_csp_policy(policy).map_err(PluginError::config)?;
    }
    let csp_nonce_enabled = inputs.csp_nonce_header.unwrap_or(config.csp_nonce_header);
    let csp_nonce_template = resolve_csp_nonce_template(ctx, csp_nonce_enabled, csp_policy);

    let anonymous_cache_control = inputs
        .anonymous_cache_control
        .or(config.anonymous_cache_control.as_deref())
        .map(parse_anonymous_cache_control)
        .transpose()
        .map_err(PluginError::config)?;

    let runtime: Arc<dyn SsrRuntime> = Arc::new(
        QuickJsSsrPool::new_with_stack_mode(
            verified.ssr_source,
            resolved.pool_size,
            resolved.max_memory_bytes,
            resolved.max_stack_bytes,
            resolved.use_large_stack_thread,
        )
        .await
        .map_err(|err| PluginError::message(err.to_string()))?,
    );

    let extra_auth_cookies = collect_framework_auth_cookies(ctx);

    let mut contributors = inputs.contributors.to_vec();
    contributors.sort_by_key(|c| c.priority());
    let mut document_hooks = inputs.document_hooks.to_vec();
    document_hooks.push(Arc::new(crate::web_ssr::trace::WebSsrDebugBarHook));
    document_hooks.sort_by_key(|h| h.priority());

    let dev_vite_client =
        config.effective_dev_vite_client(inputs.dev_vite_enabled, inputs.dev_vite_client);

    let api_version = ctx
        .app_state()
        .get::<Arc<kxed_runtime::procedure::RpcState>>()
        .map_or(1, |s| s.api_version());

    let state = Arc::new(WebSsrState {
        web_dir: dir.join("web"),
        index_html: RwLock::new(verified.index_html),
        build_id: RwLock::new(verified.build_id),
        origin,
        runtime: Arc::clone(&runtime),
        admission: RenderAdmission::new(resolved.max_concurrency, resolved.max_queued),
        budget: resolved.budget,
        max_calls: resolved.max_calls,
        api_version: AtomicU32::new(api_version),
        cookie_policy: inputs.cookie_policy.clone(),
        extra_auth_cookies,
        unrendered_routes: inputs.unrendered_routes.to_vec(),
        contributors,
        document_hooks,
        dev_vite_client,
        csp_nonce_template,
        anonymous_cache_control,
    });

    Ok((dir, runtime, state))
}
