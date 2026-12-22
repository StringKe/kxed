mod inbound;

use crate::mesh::config::MeshConfig;
use crate::mesh::error::MeshError;
use crate::mesh::guard::IpAllowlist;
use crate::mesh::handlers::MeshHandlers;
use crate::mesh::registry::MeshRegistry;
use inbound::handle_inbound_connection;
use kxed_core::AppCtx;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tokio_rustls::TlsAcceptor;
use tokio_util::sync::CancellationToken;

const ACCEPT_ERROR_BACKOFF: Duration = Duration::from_millis(50);

/// 独立私网 Mesh 监听器句柄：保存实际绑定地址、accept 循环任务与活跃入站任务计数，供优雅排空收尾。
pub(crate) struct MeshListenerHandle {
    pub(crate) bound_addr: SocketAddr,
    accept_handle: tokio::task::JoinHandle<()>,
    active_tasks: Arc<AtomicUsize>,
    done_notify: Arc<Notify>,
}

impl MeshListenerHandle {
    /// 等待 accept 循环退出与已接纳的入站连接任务在 `grace` 窗口内收尾；超时后中止 accept 任务。
    pub(crate) async fn shutdown(self, grace: Duration) {
        let deadline = tokio::time::Instant::now() + grace;
        let mut accept_handle = self.accept_handle;
        if tokio::time::timeout_at(deadline, &mut accept_handle)
            .await
            .is_err()
        {
            accept_handle.abort();
        }
        let _ = tokio::time::timeout_at(deadline, async {
            loop {
                if self.active_tasks.load(Ordering::Acquire) == 0 {
                    break;
                }
                let notified = self.done_notify.notified();
                if self.active_tasks.load(Ordering::Acquire) == 0 {
                    break;
                }
                notified.await;
            }
        })
        .await;
    }
}

pub(super) struct ActiveTaskGuard {
    active_tasks: Arc<AtomicUsize>,
    done_notify: Arc<Notify>,
}

impl Drop for ActiveTaskGuard {
    fn drop(&mut self) {
        if self.active_tasks.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.done_notify.notify_waiters();
        }
    }
}

/// 绑定独立私网 TCP 监听器并启动入站 accept 循环：
/// 在 TLS/HTTP 解析前基于内核 `peer_addr` 校验 `allow_ips` 与 `max_connections`，
/// 在 `handshake_timeout` 总预算内完成可选 TLS、精确路径与子协议校验后移交对称会话主循环。
#[allow(clippy::too_many_arguments)]
pub(crate) async fn bind_and_spawn_listener(
    bind_addr: SocketAddr,
    config: Arc<MeshConfig>,
    tls_acceptor: Option<TlsAcceptor>,
    local_slug: String,
    local_instance_id: String,
    local_boot_id: [u8; 16],
    handlers: Arc<MeshHandlers>,
    registry: Arc<MeshRegistry>,
    app_ctx: AppCtx,
    accept_stop: CancellationToken,
    session_stop: CancellationToken,
) -> Result<MeshListenerHandle, MeshError> {
    let allow_ips = Arc::new(
        IpAllowlist::parse(&config.allow_ips).map_err(|message| MeshError::Config { message })?,
    );
    let listener = TcpListener::bind(bind_addr)
        .await
        .map_err(|err| MeshError::Config {
            message: format!("failed to bind mesh listener on {bind_addr}: {err}"),
        })?;
    let bound_addr = listener.local_addr().map_err(|err| MeshError::Config {
        message: format!("failed to inspect mesh listener local address: {err}"),
    })?;

    let active_tasks = Arc::new(AtomicUsize::new(0));
    let done_notify = Arc::new(Notify::new());
    let task_counter = Arc::clone(&active_tasks);
    let task_notify = Arc::clone(&done_notify);

    let accept_handle = tokio::spawn(async move {
        loop {
            let accepted = tokio::select! {
                biased;
                () = accept_stop.cancelled() => break,
                res = listener.accept() => res,
            };
            let (tcp, peer_addr) = match accepted {
                Ok(pair) => pair,
                Err(err) => {
                    tracing::warn!(
                        target: "kxed::mesh",
                        error = %err,
                        "mesh inbound TCP accept failed"
                    );
                    tokio::select! {
                        () = accept_stop.cancelled() => break,
                        () = tokio::time::sleep(ACCEPT_ERROR_BACKOFF) => continue,
                    }
                }
            };

            let _ = tcp.set_nodelay(true);
            let peer_ip = peer_addr.ip().to_canonical();
            if !allow_ips.allows(peer_ip) {
                metrics::counter!("kxed_mesh_rejects_total", "reason" => "ip_not_allowed")
                    .increment(1);
                tracing::warn!(
                    target: "kxed::mesh",
                    %peer_ip,
                    "rejected mesh inbound TCP connection by allow_ips"
                );
                drop(tcp);
                continue;
            }
            let Some(conn_guard) = registry.try_acquire_inbound(config.max_connections) else {
                metrics::counter!("kxed_mesh_rejects_total", "reason" => "max_connections")
                    .increment(1);
                tracing::warn!(
                    target: "kxed::mesh",
                    %peer_ip,
                    max_connections = config.max_connections,
                    "rejected mesh inbound TCP connection: max_connections reached"
                );
                drop(tcp);
                continue;
            };

            task_counter.fetch_add(1, Ordering::AcqRel);
            let task_guard = ActiveTaskGuard {
                active_tasks: Arc::clone(&task_counter),
                done_notify: Arc::clone(&task_notify),
            };
            let conn_config = Arc::clone(&config);
            let conn_tls = tls_acceptor.clone();
            let conn_slug = local_slug.clone();
            let conn_instance = local_instance_id.clone();
            let conn_handlers = Arc::clone(&handlers);
            let conn_registry = Arc::clone(&registry);
            let conn_app_ctx = app_ctx.clone();
            let conn_stop = session_stop.clone();

            tokio::spawn(async move {
                handle_inbound_connection(
                    tcp,
                    peer_ip,
                    conn_config,
                    conn_tls,
                    conn_slug,
                    conn_instance,
                    local_boot_id,
                    conn_handlers,
                    conn_registry,
                    conn_app_ctx,
                    conn_stop,
                    conn_guard,
                    task_guard,
                )
                .await;
            });
        }
        drop(listener);
    });

    Ok(MeshListenerHandle {
        bound_addr,
        accept_handle,
        active_tasks,
        done_notify,
    })
}
