use super::*;

#[derive(Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum StructuredDispatchError {
    Business { code: u16, retryable: bool },
    Transport { status: u16, message: String },
}

impl From<DispatchError> for StructuredDispatchError {
    fn from(error: DispatchError) -> Self {
        let error = AppErr::from(error);
        Self::Transport {
            status: error.status().as_u16(),
            message: error.to_string(),
        }
    }
}

#[dispatch]
async fn structured_dispatch(
    _ctx: &AppCtx,
    payload: Vec<u8>,
    fail: bool,
) -> std::result::Result<usize, StructuredDispatchError> {
    if fail {
        Err(StructuredDispatchError::Business {
            code: 42,
            retryable: true,
        })
    } else {
        Ok(payload.len())
    }
}

#[dispatch]
async fn mapped_dispatch(
    _ctx: &AppCtx,
    value: u32,
) -> std::result::Result<u32, StructuredDispatchError> {
    Ok(value * 2)
}

/// 派生 kind 与 `#[task]` / `#[resident]` 共用同一张 u16 表，碰撞时改函数名会
/// 连带改掉全部调用点；显式 kind 是唯一不动 API 的补救。
const PINNED_DISPATCH_KIND: u16 = 60_001;

#[dispatch(kind = 60_001)]
async fn pinned_dispatch(
    _ctx: &AppCtx,
    value: u32,
) -> std::result::Result<u32, StructuredDispatchError> {
    Ok(value + 1)
}

static LOCAL_DISPATCH_DROPPED: AtomicBool = AtomicBool::new(false);

struct LocalDispatchDrop;

impl Drop for LocalDispatchDrop {
    fn drop(&mut self) {
        LOCAL_DISPATCH_DROPPED.store(true, Ordering::Release);
    }
}

#[dispatch]
async fn blocked_dispatch(_ctx: &AppCtx) -> std::result::Result<(), StructuredDispatchError> {
    let _drop = LocalDispatchDrop;
    std::future::pending().await
}

#[dispatch]
async fn handler_identity(
    ctx: &AppCtx,
    probe: u8,
) -> std::result::Result<(u8, bool), StructuredDispatchError> {
    Ok((probe, ctx.identity().is_none()))
}

/// 测试 runtime 不经 assembly 启动，AppState 里没有 `RuntimeViewState`：调用方上下文单独带上它。
pub(super) fn caller_ctx(runtime: &Arc<Runtime>) -> AppCtx {
    let view = crate::assembly::RuntimeViewState {
        runtime: runtime.clone(),
    };
    AppCtx::new(crate::plugin::AppState::with_framework_state(view).expect("caller state"))
}

fn identified_caller(runtime: &Arc<Runtime>) -> AppCtx {
    let request = RequestContext::new("dispatch-caller", caller_ctx(runtime).app_state());
    let guard = GuardName::new("user").expect("guard");
    let identity = Identity::new(guard, "subject", "session").expect("identity");
    request.set_identity(Arc::new(identity)).expect("identity");
    let ctx = AppCtx::with_request(request);
    assert!(ctx.identity().is_some());
    ctx
}

pub(super) async fn dispatch_runtime(node: u128, seed: Option<String>) -> Arc<Runtime> {
    dispatch_runtime_with_capability(node, seed, true).await
}

pub(super) async fn dispatch_runtime_with_capability(
    node: u128,
    seed: Option<String>,
    executor: bool,
) -> Arc<Runtime> {
    let mut config = InternalFabricConfig::with_ephemeral_ports().expect("dispatch config");
    config.node_id = kxed_fabric::NodeId(node);
    config.generation = node as u64;
    config.seeds = seed.into_iter().collect();
    // seeds 非空的进程 quorum 必须 >= 2，boot 会复核；这里只验证 dispatch 选路。
    config.placement_quorum = if config.seeds.is_empty() { 1 } else { 2 };
    if !executor {
        config.capabilities = NodeCapabilities::PUBLIC_CONNECTIONS;
    }
    boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("dispatch runtime")
}

pub(super) async fn wait_for_dispatch_mesh(left: &FabricHandle, right: &FabricHandle) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if left.chitchat_live() == 2
                && right.chitchat_live() == 2
                && left.session_count() == 1
                && right.session_count() == 1
                && left.outbound_credit(right.local_id()) > 0
                && right.outbound_credit(left.local_id()) > 0
                && left.peer_accepting(right.local_id())
                && right.peer_accepting(left.local_id())
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("dispatch mesh did not form");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn structured_dispatch_error_keeps_its_type_locally_and_across_tcp() {
    let _app_guard = APP_SLOT.clone().lock_owned().await;
    let local = dispatch_runtime(300, None).await;
    let ctx = caller_ctx(&local);
    assert_eq!(
        structured_dispatch(&ctx, vec![1], true).await,
        Err(StructuredDispatchError::Business {
            code: 42,
            retryable: true,
        })
    );
    drop(ctx);
    local.shutdown().await.expect("local shutdown");

    let remote = dispatch_runtime(100, None).await;
    let caller = dispatch_runtime_with_capability(
        200,
        Some(
            remote
                .fabric
                .gossip_advertise()
                .expect("remote gossip address")
                .to_string(),
        ),
        false,
    )
    .await;
    wait_for_dispatch_mesh(&caller.fabric, &remote.fabric).await;
    assert_eq!(
        caller
            .fabric
            .eligible_task_loads()
            .into_iter()
            .map(|(node, _)| node)
            .collect::<Vec<_>>(),
        vec![remote.fabric.local_id()]
    );
    let ctx = caller_ctx(&caller);

    assert_eq!(structured_dispatch(&ctx, vec![1, 2, 3], false).await, Ok(3));
    assert_eq!(mapped_dispatch(&ctx, 3).await, Ok(6));
    assert_eq!(
        structured_dispatch(&ctx, vec![1], true).await,
        Err(StructuredDispatchError::Business {
            code: 42,
            retryable: true,
        })
    );
    assert_eq!(
        structured_dispatch(&ctx, vec![0; kxed_fabric::MAX_PAYLOAD + 1], false).await,
        Err(StructuredDispatchError::Transport {
            status: StatusCode::PAYLOAD_TOO_LARGE.as_u16(),
            message: "dispatch payload is too large".to_string(),
        })
    );
    // 远端执行侧注入的是执行进程的上下文，调用方的请求身份不随调用过去。
    assert_eq!(
        handler_identity(&identified_caller(&caller), 7).await,
        Ok((7, true))
    );

    drop(ctx);
    caller.shutdown().await.expect("caller shutdown");
    remote.shutdown().await.expect("remote shutdown");
}

#[tokio::test]
async fn local_dispatch_uses_the_default_deadline_and_cancels_work() {
    let _app_guard = APP_SLOT.clone().lock_owned().await;
    let local = dispatch_runtime(400, None).await;
    let ctx = caller_ctx(&local);
    LOCAL_DISPATCH_DROPPED.store(false, Ordering::Release);

    tokio::time::pause();
    let call = tokio::spawn(async move { blocked_dispatch(&ctx).await });
    tokio::task::yield_now().await;
    tokio::time::advance(Duration::from_secs(5)).await;
    let result = call.await.expect("dispatch task");
    tokio::time::resume();

    assert_eq!(
        result,
        Err(StructuredDispatchError::Transport {
            status: StatusCode::GATEWAY_TIMEOUT.as_u16(),
            message: "dispatch timed out".to_owned(),
        })
    );
    assert!(LOCAL_DISPATCH_DROPPED.load(Ordering::Acquire));
    local.shutdown().await.expect("local shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_explicit_dispatch_kind_replaces_the_derived_one() {
    let _app_guard = APP_SLOT.clone().lock_owned().await;
    let derived = __task_kind_of(concat!(env!("CARGO_CRATE_NAME"), "::pinned_dispatch"));
    assert_ne!(derived, PINNED_DISPATCH_KIND);
    assert!(crate::mailbox::dispatch_registration(derived).is_none());
    let registration = crate::mailbox::dispatch_registration(PINNED_DISPATCH_KIND)
        .expect("the explicit kind is the registered one");
    assert_eq!(
        registration.name,
        concat!(env!("CARGO_CRATE_NAME"), "::pinned_dispatch")
    );
    assert_eq!(
        registration.source,
        concat!(module_path!(), "::pinned_dispatch")
    );

    let local = dispatch_runtime(500, None).await;
    let ctx = caller_ctx(&local);
    assert_eq!(pinned_dispatch(&ctx, 41).await, Ok(42));
    drop(ctx);
    local.shutdown().await.expect("local shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_local_dispatch_handler_does_not_inherit_the_caller_identity() {
    let _app_guard = APP_SLOT.clone().lock_owned().await;
    let local = dispatch_runtime(510, None).await;
    let ctx = identified_caller(&local);
    assert_eq!(handler_identity(&ctx, 3).await, Ok((3, true)));
    drop(ctx);
    local.shutdown().await.expect("local shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dispatch_from_a_context_without_an_operational_runtime_is_unavailable() {
    let _app_guard = APP_SLOT.clone().lock_owned().await;
    let unavailable = Err(StructuredDispatchError::Transport {
        status: StatusCode::SERVICE_UNAVAILABLE.as_u16(),
        message: "dispatch unavailable".to_owned(),
    });
    let detached = AppCtx::new(crate::plugin::AppState::default());
    assert_eq!(mapped_dispatch(&detached, 1).await, unavailable);

    let local = dispatch_runtime(520, None).await;
    let ctx = caller_ctx(&local);
    assert_eq!(mapped_dispatch(&ctx, 1).await, Ok(2));
    local.end_operations();
    assert_eq!(mapped_dispatch(&ctx, 1).await, unavailable);
    drop(ctx);
    local.shutdown().await.expect("local shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_idle_caller_runs_dispatch_locally_and_a_busy_one_routes_to_the_idle_peer() {
    let _app_guard = APP_SLOT.clone().lock_owned().await;
    let peer = dispatch_runtime(700, None).await;
    let caller = dispatch_runtime(
        800,
        Some(
            peer.fabric
                .gossip_advertise()
                .expect("peer gossip")
                .to_string(),
        ),
    )
    .await;
    wait_for_dispatch_mesh(&caller.fabric, &peer.fabric).await;
    tokio::time::timeout(Duration::from_secs(5), async {
        while caller.fabric.eligible_task_load_snapshot().len() != 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("peer did not become a dispatch candidate");
    let ctx = caller_ctx(&caller);

    let first = crate::mailbox::dispatch_route(&ctx).expect("first route");
    assert!(first.is_local());
    let second = crate::mailbox::dispatch_route(&ctx).expect("second route");
    assert_eq!(second.target, peer.fabric.local_id());
    drop((first, second));
    assert!(crate::mailbox::dispatch_route(&ctx)
        .expect("third route")
        .is_local());

    drop(ctx);
    caller.shutdown().await.expect("caller shutdown");
    peer.shutdown().await.expect("peer shutdown");
}
