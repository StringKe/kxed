use super::CommandTasks;
use super::assets;
use super::socket::ForwardSlot;
use kxed_core::http::Router;
use kxed_core::http::StatusCode;
use kxed_core::http::extract::Request;
use kxed_core::http::response::IntoResponse;
use kxed_core::http::router::{get, post};
use kxed_core::plugin::PluginTasks;
use kxed_core::{AppCtx, AppErr};
use kxed_livecell::{Layout, LivecellRuntime};
use std::sync::Arc;

mod admit;
mod cache;
#[cfg(all(test, feature = "cache"))]
mod cache_tests;
mod cacheable;
mod command;
mod exits;
mod host;
#[cfg(test)]
mod host_tests;
mod page;
#[cfg(test)]
mod page_tests;
mod reply;
pub(crate) mod slash;
pub(crate) mod upload;

pub(super) use admit::{Caller, LocalGate, admit, rejection_response};
pub(crate) use admit::{peer_addr, proxied_client};
pub(super) use command::raw_message_payload;
use command::{Target, command};
pub(crate) use host::{AdminHosts, mount_hosts, normalize_host};
pub(crate) use page::PageCsp;
pub use page::not_found_page;
pub(super) use reply::{
    failure_response, json_bytes, protocol_error_response, retry_after, status_with_cookie,
};

/// forward 可能在运行期才激活：每个请求从 slot 读取转发器，slot 为空时走本机路径与本机准入闸。
pub(super) fn router(
    endpoint: &str,
    runtime: Arc<LivecellRuntime>,
    layout: Layout,
    slot: Arc<ForwardSlot>,
    local_gate: Arc<LocalGate>,
    tasks: PluginTasks,
    cache_max_age: std::time::Duration,
) -> Router {
    let post_runtime = runtime.clone();
    let query_runtime = runtime.clone();
    let upload_runtime = runtime.clone();
    let post_slot = slot.clone();
    let query_slot = slot.clone();
    let upload_slot = slot.clone();
    let post_commands = CommandTasks::installed(tasks.clone());
    let query_commands = post_commands.clone();
    let post_gate = local_gate.clone();
    let methods = post(move |ctx: AppCtx, request: Request| {
        let forward = post_slot.get();
        let target = Target {
            runtime: post_runtime.clone(),
            commands: post_commands.clone(),
            local_gate: forward.is_none().then(|| post_gate.clone()),
        };
        async move { command(target, forward, ctx, request, false).await }
    })
    .fallback(move |ctx: AppCtx, request: Request| {
        let target = Target {
            runtime: query_runtime.clone(),
            commands: query_commands.clone(),
            local_gate: None,
        };
        let forward = query_slot.get();
        async move {
            if request.method().as_str() != "QUERY" {
                return AppErr::new(StatusCode::METHOD_NOT_ALLOWED, "method not allowed")
                    .with_code("livecell_method_unsupported")
                    .into_response();
            }
            command(target, forward, ctx, request, true).await
        }
    });
    let mut router = Router::new().route(endpoint, methods);
    router = super::sse::routes(router, endpoint, runtime.clone(), slot.clone());
    let upload_tasks = upload::UploadTasks::new(tasks, runtime.config().max_in_flight_uploads);
    #[cfg(feature = "livecell-object-store")]
    {
        router = direct_routes(router, endpoint, &runtime, &slot, &upload_tasks);
    }
    let import_runtime = upload_runtime.clone();
    let import_slot = upload_slot.clone();
    let import_tasks = upload_tasks.clone();
    router = router.route(
        &format!("{endpoint}/upload/import"),
        post(move |ctx: AppCtx, request: Request| {
            let runtime = import_runtime.clone();
            let forward = import_slot.get();
            let tasks = import_tasks.clone();
            async move {
                let incoming = upload::Incoming::Import;
                upload::upload(runtime.as_ref(), forward, &tasks, ctx, request, incoming).await
            }
        }),
    );
    router = router.route(
        &format!("{endpoint}/upload"),
        post(move |ctx: AppCtx, request: Request| {
            let runtime = upload_runtime.clone();
            let forward = upload_slot.get();
            let tasks = upload_tasks.clone();
            async move {
                let incoming = upload::Incoming::File;
                upload::upload(runtime.as_ref(), forward, &tasks, ctx, request, incoming).await
            }
        }),
    );
    router = router.route(&format!("{endpoint}/runtime.js"), get(assets::runtime));
    router = router.route(&format!("{endpoint}/style.css"), get(assets::style));
    router = router.route(&format!("{endpoint}/favicon.svg"), get(assets::favicon));
    let asset_layout = layout.clone();
    let asset_runtime = runtime.clone();
    router = router.route(
        &format!("{endpoint}/assets/{{*asset}}"),
        get(
            move |kxed_core::http::extract::Path(asset): kxed_core::http::extract::Path<String>| {
                let layout = asset_layout.clone();
                let runtime = asset_runtime.clone();
                async move { assets::layout(layout, runtime, asset).await }
            },
        ),
    );
    for path in runtime.paths() {
        let cache = runtime.is_cacheable_page(&path).then_some(cache_max_age);
        router = page::page_route(
            router,
            endpoint,
            page::PageRoute { path, cache },
            runtime.clone(),
            layout.clone(),
            slot.clone(),
            local_gate.clone(),
        );
    }
    router
}

/// 直传端点只读 AppState 里的 `ObjectStoreUploads`，没有它时回 `UploadUnavailable`。
#[cfg(feature = "livecell-object-store")]
fn direct_routes(
    router: Router,
    endpoint: &str,
    runtime: &Arc<LivecellRuntime>,
    slot: &Arc<ForwardSlot>,
    tasks: &upload::UploadTasks,
) -> Router {
    let grant_runtime = runtime.clone();
    let complete_runtime = runtime.clone();
    let grant_slot = slot.clone();
    let complete_slot = slot.clone();
    let grant_tasks = tasks.clone();
    let complete_tasks = tasks.clone();
    router
        .route(
            &format!("{endpoint}/upload/direct"),
            post(move |ctx: AppCtx, request: Request| {
                let runtime = grant_runtime.clone();
                let forward = grant_slot.get();
                let tasks = grant_tasks.clone();
                async move {
                    upload::direct::grant(runtime.as_ref(), forward, &tasks, ctx, request).await
                }
            }),
        )
        .route(
            &format!("{endpoint}/upload/direct/complete"),
            post(move |ctx: AppCtx, request: Request| {
                let runtime = complete_runtime.clone();
                let forward = complete_slot.get();
                let tasks = complete_tasks.clone();
                async move {
                    upload::direct::complete(runtime.as_ref(), forward, &tasks, ctx, request).await
                }
            }),
        )
}
