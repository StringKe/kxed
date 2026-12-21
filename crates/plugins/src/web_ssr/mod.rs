//! 框架无关的进程内嵌入式 QuickJS (`rquickjs`) + 白名单 `llrt_*` Web SSR 插件。

mod admission;
mod bridge;
mod bytecode;
mod command;
mod config;
mod context;
mod cookie;
mod cors_exempt;
mod csp;
mod document;
mod error;
mod failure;
mod hook;
mod http;
mod http_assets;
mod http_shell;
mod plugin;
mod public_paths;
mod rejections;
mod render;
mod runtime;
mod runtime_worker;
mod sandbox;
mod smoke;
mod stack_exec;
mod startup;
mod timers;
mod trace;
mod watcher;

#[cfg(test)]
mod tests;

pub use bridge::push_response_cookie;
pub use config::{
    default_pool_size, validate_origin, WebSsrConfig, DEFAULT_BUDGET_MS, DEFAULT_CONCURRENCY,
    DEFAULT_DEBUG_STACK_LIMIT_BYTES, DEFAULT_MAX_SSR_CALLS, DEFAULT_MEMORY_LIMIT_BYTES,
    DEFAULT_STACK_LIMIT_BYTES,
};
pub use context::{
    KxedSsrContext, KxedSsrHydrateContext, KxedSsrRequest, KxedSsrResult, KxedSsrServerOnly,
    KxedSsrViewer,
};
pub use cookie::{
    append_set_cookies, apply_cache_and_vary_headers, apply_cache_and_vary_headers_with_default,
    SsrCookiePolicy, SsrSetCookie,
};
#[cfg(feature = "security")]
pub(crate) use cors_exempt::WebSsrCorsExemptPaths;
pub use error::WebSsrError;
pub use escape_exports::{escape_html, escape_json_str, escape_script_json};
pub use hook::{
    SsrContributeCtx, SsrContribution, SsrContributor, SsrDocumentHook, SsrDocumentHookCtx,
    SsrDocumentHookSlot, SsrHookOutput,
};
pub use plugin::{WebSsrCapability, WebSsrPlugin};
pub use render::{
    SsrRenderConfig, SsrRenderer, SsrTemplate, DEFAULT_RENDER_BUDGET, DEFAULT_RENDER_CONCURRENCY,
    DEFAULT_RENDER_MEMORY_LIMIT,
};
pub use smoke::{
    scan_ssr_bundle_blacklisted_imports, sha256_hex, smoke_check_ssr_bundle, verify_dist_artifacts,
    verify_ssr_bundle_file, SmokeCheckReport, SmokeOptions, VerifiedBuild,
};

mod escape;
mod escape_exports {
    pub use super::escape::{escape_html, escape_json_str, escape_script_json};
}
