use super::*;

#[derive(Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum StructuredDispatchError {
    Business { code: u16, retryable: bool },
    Transport { status: u16, message: String },
}

impl From<AppErr> for StructuredDispatchError {
    fn from(error: AppErr) -> Self {
        Self::Transport {
            status: error.status().as_u16(),
            message: error.to_string(),
        }
    }
}

#[dispatch]
async fn structured_dispatch(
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
async fn mapped_dispatch(value: u32) -> std::result::Result<u32, StructuredDispatchError> {
    Ok(value * 2)
}

/// 派生 kind 与 `#[task]` / `#[resident]` 共用同一张 u16 表，碰撞时改函数名会
/// 连带改掉全部调用点；显式 kind 是唯一不动 API 的补救。
const PINNED_DISPATCH_KIND: u16 = 60_001;

#[dispatch(kind = 60_001)]
async fn pinned_dispatch(value: u32) -> std::result::Result<u32, StructuredDispatchError> {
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
async fn blocked_dispatch() -> std::result::Result<(), StructuredDispatchError> {
    let _drop = LocalDispatchDrop;
    std::future::pending().await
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

pub(super) async fn wait_for_dispatch_mesh(left: &Runtime, right: &Runtime) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if left.fabric.chitchat_live() == 2
                && right.fabric.chitchat_live() == 2
                && left.fabric.session_count() == 1
                && right.fabric.session_count() == 1
                && left.fabric.outbound_credit(right.fabric.local_id()) > 0
                && right.fabric.outbound_credit(left.fabric.local_id()) > 0
                && left.fabric.peer_accepting(right.fabric.local_id())
                && right.fabric.peer_accepting(left.fabric.local_id())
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
    *ACTIVE_RUNTIME.write() = Arc::downgrade(&local);
    assert_eq!(
        structured_dispatch(vec![1], true).await,
        Err(StructuredDispatchError::Business {
            code: 42,
            retryable: true,
        })
    );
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
    wait_for_dispatch_mesh(&caller, &remote).await;
    assert_eq!(
        caller
            .fabric
            .eligible_task_loads()
            .into_iter()
            .map(|(node, _)| node)
            .collect::<Vec<_>>(),
        vec![remote.fabric.local_id()]
    );
    *ACTIVE_RUNTIME.write() = Arc::downgrade(&caller);

    assert_eq!(structured_dispatch(vec![1, 2, 3], false).await, Ok(3));
    assert_eq!(mapped_dispatch(3).await, Ok(6));
    assert_eq!(
        structured_dispatch(vec![1], true).await,
        Err(StructuredDispatchError::Business {
            code: 42,
            retryable: true,
        })
    );
    assert_eq!(
        structured_dispatch(vec![0; kxed_fabric::MAX_PAYLOAD + 1], false).await,
        Err(StructuredDispatchError::Transport {
            status: StatusCode::PAYLOAD_TOO_LARGE.as_u16(),
            message: "dispatch payload is too large".to_string(),
        })
    );

    caller.shutdown().await.expect("caller shutdown");
    remote.shutdown().await.expect("remote shutdown");
}

#[tokio::test]
async fn local_dispatch_uses_the_default_deadline_and_cancels_work() {
    let _app_guard = APP_SLOT.clone().lock_owned().await;
    let local = dispatch_runtime(400, None).await;
    *ACTIVE_RUNTIME.write() = Arc::downgrade(&local);
    LOCAL_DISPATCH_DROPPED.store(false, Ordering::Release);

    tokio::time::pause();
    let call = tokio::spawn(blocked_dispatch());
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
    let derived = __task_kind_of(concat!(module_path!(), "::pinned_dispatch"));
    assert_ne!(derived, PINNED_DISPATCH_KIND);
    assert!(crate::mailbox::dispatch_registration(derived).is_none());
    let registration = crate::mailbox::dispatch_registration(PINNED_DISPATCH_KIND)
        .expect("the explicit kind is the registered one");
    assert_eq!(
        registration.name,
        concat!(module_path!(), "::pinned_dispatch")
    );

    let local = dispatch_runtime(500, None).await;
    *ACTIVE_RUNTIME.write() = Arc::downgrade(&local);
    assert_eq!(pinned_dispatch(41).await, Ok(42));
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
    wait_for_dispatch_mesh(&caller, &peer).await;
    tokio::time::timeout(Duration::from_secs(5), async {
        while caller.fabric.eligible_task_load_snapshot().len() != 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("peer did not become a dispatch candidate");
    *ACTIVE_RUNTIME.write() = Arc::downgrade(&caller);

    let first = crate::mailbox::dispatch_route().expect("first route");
    assert!(first.is_local());
    let second = crate::mailbox::dispatch_route().expect("second route");
    assert_eq!(second.target, peer.fabric.local_id());
    drop((first, second));
    assert!(crate::mailbox::dispatch_route()
        .expect("third route")
        .is_local());

    caller.shutdown().await.expect("caller shutdown");
    peer.shutdown().await.expect("peer shutdown");
}
