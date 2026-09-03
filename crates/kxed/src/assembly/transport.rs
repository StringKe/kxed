use super::transport_spawn::BoundSockets;
use super::{MailboxPlugin, RuntimeViewState};
use crate::plugin::{
    Plugin, PluginBuild, PluginDependencies, PluginDrain, PluginFuture, PluginReady, PluginResult,
    PluginShutdown, PluginStart,
};
use crate::{
    http_bind, App, PluginError, PluginId, PluginRoutes, Router, Runtime, TcpFn, TcpFramer, UdpFn,
};
use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

pub(crate) struct TransportState {
    pub(crate) http: SocketAddr,
    pub(crate) ws: Option<SocketAddr>,
    pub(crate) tcp: Option<SocketAddr>,
    pub(crate) udp: Option<SocketAddr>,
    pub(crate) management: Option<SocketAddr>,
}

pub(crate) struct TransportPlugin {
    after: Vec<PluginId>,
    pending: Option<PendingTransport>,
    runtime: Option<Arc<Runtime>>,
    router: Option<Router>,
    pub(super) tcp: Option<TcpFn>,
    pub(super) tcp_framer: Arc<dyn TcpFramer>,
    pub(super) tcp_default_framer: bool,
    pub(super) udp: Option<UdpFn>,
    http_addr: Option<SocketAddr>,
    ws_addr: Option<SocketAddr>,
    tcp_addr: Option<SocketAddr>,
    udp_addr: Option<SocketAddr>,
    management_addr: Option<SocketAddr>,
    pub(super) public_enabled: bool,
}

impl TransportPlugin {
    pub(crate) fn from_app(
        app: &mut App,
        capabilities: kxed_core::ProcessCapabilities,
        after: Vec<PluginId>,
    ) -> Self {
        Self {
            after,
            pending: None,
            runtime: None,
            router: Some(std::mem::take(&mut app.router)),
            tcp: app.tcp.take(),
            tcp_framer: app.tcp_framer.clone(),
            tcp_default_framer: app.tcp_default_framer,
            udp: app.udp.take(),
            http_addr: app.http_addr,
            ws_addr: app.ws_addr,
            tcp_addr: app.tcp_addr,
            udp_addr: app.udp_addr,
            management_addr: app.management_addr,
            public_enabled: capabilities
                .contains(kxed_core::ProcessCapabilities::PUBLIC_CONNECTIONS),
        }
    }

    fn runtime(ctx: &impl RuntimeContext) -> PluginResult<Arc<Runtime>> {
        Ok(ctx.runtime_state()?.runtime.clone())
    }
}

impl Plugin for TransportPlugin {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.require::<MailboxPlugin>();
        for plugin in &self.after {
            dependencies.after_id(*plugin);
        }
    }

    fn build(&mut self, _ctx: &mut PluginBuild) -> PluginResult {
        if let Some(error) = self
            .router
            .as_ref()
            .and_then(|router| router.startup_errors.first())
        {
            return Err(error.clone().into());
        }
        if self.public_enabled && self.tcp_framer.max_frame_len() == 0 {
            return Err("TcpFramer::max_frame_len must be greater than zero".into());
        }
        Ok(())
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let runtime = Self::runtime(&ctx)?;
            let routes = ctx.state::<PluginRoutes>()?.seal()?;
            self.router
                .as_mut()
                .ok_or_else(|| PluginError::message("transport routes were already consumed"))?
                .ws
                .extend(routes);
            let (addresses, pending) = self.prepare_servers(runtime.clone()).await?;
            ctx.provide(addresses)?;
            self.runtime = Some(runtime);
            self.pending = Some(pending);
            Ok(())
        })
    }

    fn ready<'a>(&'a mut self, ctx: PluginReady) -> PluginFuture<'a> {
        Box::pin(async move {
            let runtime = Self::runtime(&ctx)?;
            let pending = self
                .pending
                .take()
                .ok_or_else(|| PluginError::message("transport resources were not prepared"))?;
            let pipeline = ctx.seal_http_pipeline()?;
            self.spawn_servers(pending.runtime, pending.router, pending.sockets, pipeline)?;
            if !transport_tasks_healthy(&runtime) {
                return Err("a transport task exited during startup".into());
            }
            let supervisor = runtime.clone();
            let stop = ctx.stop_token();
            ctx.spawn("supervisor", async move {
                loop {
                    if !transport_tasks_healthy(&supervisor) {
                        return Err("a transport task exited unexpectedly".into());
                    }
                    tokio::select! {
                        biased;
                        _ = stop.cancelled() => return Ok(()),
                        _ = tokio::time::sleep(Duration::from_millis(50)) => {}
                    }
                }
            })?;
            runtime.ready.store(true, Ordering::SeqCst);
            Ok(())
        })
    }

    fn drain<'a>(&'a mut self, ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            let runtime = Self::runtime(&ctx)?;
            runtime.begin_shutdown();
            runtime.close_connections();
            runtime.stop_tasks(ctx.deadline()).await;
            Ok(())
        })
    }

    fn shutdown<'a>(&'a mut self, ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            let runtime = Self::runtime(&ctx)?;
            self.pending.take();
            let errors = std::mem::take(&mut *runtime.task_errors.lock());
            self.runtime.take();
            if errors.is_empty() {
                Ok(())
            } else {
                Err(errors.join("; ").into())
            }
        })
    }
}

fn transport_tasks_healthy(runtime: &Runtime) -> bool {
    runtime.task_errors.lock().is_empty()
        && runtime.tasks.lock().iter().all(|task| !task.is_finished())
}

trait RuntimeContext {
    fn runtime_state(&self) -> PluginResult<Arc<RuntimeViewState>>;
}

macro_rules! runtime_context {
    ($context:ty) => {
        impl RuntimeContext for $context {
            fn runtime_state(&self) -> PluginResult<Arc<RuntimeViewState>> {
                self.state::<RuntimeViewState>()
            }
        }
    };
}

runtime_context!(PluginStart);
runtime_context!(PluginReady);
runtime_context!(PluginDrain);
runtime_context!(PluginShutdown);

impl TransportPlugin {
    async fn prepare_servers(
        &mut self,
        runtime: Arc<Runtime>,
    ) -> PluginResult<(TransportState, PendingTransport)> {
        let http_addr = self
            .http_addr
            .ok_or_else(|| PluginError::message("server.http.bind is unavailable"))?;
        let (ws_addr, tcp_addr, udp_addr) = self.public_addresses()?;
        let (http_listener, actual_http) = http_bind(http_addr)
            .await
            .map_err(|error| error.to_string())?;
        let router = self
            .router
            .take()
            .ok_or_else(|| PluginError::message("transport routes were already consumed"))?;
        let separate_ws = self.public_enabled && ws_addr.is_some() && !router.ws.is_empty();
        let ws_listener = if separate_ws {
            let target = ws_addr.expect("separate WebSocket address was checked");
            Some(http_bind(target).await.map_err(|error| error.to_string())?)
        } else {
            None
        };
        let tcp_listener = match tcp_addr {
            Some(addr) => {
                let listener = tokio::net::TcpListener::bind(addr)
                    .await
                    .map_err(|error| error.to_string())?;
                let actual = listener.local_addr().map_err(|error| error.to_string())?;
                Some((listener, actual))
            }
            None => None,
        };
        let udp_socket = match udp_addr {
            Some(addr) => {
                let socket = tokio::net::UdpSocket::bind(addr)
                    .await
                    .map_err(|error| error.to_string())?;
                let actual = socket.local_addr().map_err(|error| error.to_string())?;
                Some((socket, actual))
            }
            None => None,
        };
        let management_listener = match self.management_addr {
            Some(addr) => Some(http_bind(addr).await.map_err(|error| error.to_string())?),
            None => None,
        };
        let addresses = TransportState {
            http: actual_http,
            ws: ws_listener
                .as_ref()
                .map(|(_, addr)| *addr)
                .or((self.public_enabled && !router.ws.is_empty()).then_some(actual_http)),
            tcp: tcp_listener.as_ref().map(|(_, addr)| *addr),
            udp: udp_socket.as_ref().map(|(_, addr)| *addr),
            management: management_listener.as_ref().map(|(_, addr)| *addr),
        };
        Ok((
            addresses,
            PendingTransport {
                runtime,
                router,
                sockets: BoundSockets {
                    http_listener,
                    actual_http,
                    ws_listener,
                    tcp_listener,
                    udp_socket,
                    management_listener,
                },
            },
        ))
    }

    fn public_addresses(
        &self,
    ) -> PluginResult<(Option<SocketAddr>, Option<SocketAddr>, Option<SocketAddr>)> {
        if !self.public_enabled {
            return Ok((None, None, None));
        }
        Ok((self.ws_addr, self.tcp_addr, self.udp_addr))
    }
}

struct PendingTransport {
    runtime: Arc<Runtime>,
    router: Router,
    sockets: BoundSockets,
}

impl Drop for TransportPlugin {
    fn drop(&mut self) {
        self.pending.take();
        if let Some(runtime) = self.runtime.take() {
            runtime.emergency_stop();
        }
    }
}
