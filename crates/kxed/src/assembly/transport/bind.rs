use super::spawn::BoundSockets;
use super::{TransportPlugin, TransportState};
use crate::protocol::http::static_files;
use crate::protocol::tls::TlsAcceptors;
use crate::{http_bind, PluginError, PluginResult, Router, Runtime};
use std::net::SocketAddr;
use std::sync::Arc;

pub(super) struct PendingTransport {
    pub(super) runtime: Arc<Runtime>,
    pub(super) router: Router,
    pub(super) sockets: BoundSockets,
    pub(super) tls: TlsAcceptors,
}

impl TransportPlugin {
    pub(super) async fn prepare_servers(
        &mut self,
        runtime: Arc<Runtime>,
    ) -> PluginResult<(TransportState, PendingTransport)> {
        let http_addr = self
            .http_addr
            .ok_or_else(|| PluginError::message("server.http.bind is unavailable"))?;
        let (ws_addr, tcp_addr, udp_addr) = self.public_addresses()?;
        // 证书与私钥和监听在同一阶段加载：失败时走 start rollback，不留下已绑定的端口。
        // 公开连接关闭的进程只有运维 HTTP 面，与 management 一样保持明文。
        let settings = self.serve.tls.as_ref().filter(|_| self.public_enabled);
        let tls = TlsAcceptors::load(settings, self.serve.h2.is_some())?;
        let (http_listener, actual_http) = http_bind(http_addr)
            .await
            .map_err(bind_failed("server.http.bind", http_addr))?;
        let mut router = self
            .router
            .take()
            .ok_or_else(|| PluginError::message("transport routes were already consumed"))?;
        // 静态挂载在 pipeline 之前进入应用 graph，与普通路由经过同一组 Security、Auth 层。
        router.inner = static_files::mount(router.inner, &self.serve.static_mounts)?;
        let separate_ws = self.public_enabled && ws_addr.is_some() && !router.ws.is_empty();
        let ws_listener = if separate_ws {
            let target = ws_addr.expect("separate WebSocket address was checked");
            let failed = bind_failed("server.websocket.bind", target);
            Some(http_bind(target).await.map_err(failed)?)
        } else {
            None
        };
        let tcp_listener = match tcp_addr {
            Some(addr) => {
                let listener = tokio::net::TcpListener::bind(addr)
                    .await
                    .map_err(bind_failed("server.tcp.bind", addr))?;
                let actual = listener
                    .local_addr()
                    .map_err(bind_failed("server.tcp.bind", addr))?;
                Some((listener, actual))
            }
            None => None,
        };
        let udp_socket = match udp_addr {
            Some(addr) => {
                let socket = tokio::net::UdpSocket::bind(addr)
                    .await
                    .map_err(bind_failed("server.udp.bind", addr))?;
                let actual = socket
                    .local_addr()
                    .map_err(bind_failed("server.udp.bind", addr))?;
                Some((socket, actual))
            }
            None => None,
        };
        let management_listener = match self.management_addr {
            Some(addr) => {
                let failed = bind_failed("server.management.bind", addr);
                Some(http_bind(addr).await.map_err(failed)?)
            }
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
                    ws_listener,
                    tcp_listener,
                    udp_socket,
                    management_listener,
                },
                tls,
            },
        ))
    }

    fn public_addresses(
        &self,
    ) -> PluginResult<(Option<SocketAddr>, Option<SocketAddr>, Option<SocketAddr>)> {
        if !self.public_enabled {
            return Ok((None, None, None));
        }
        // 没有注册 handler 的协议不占端口：空 listener 只会接受连接再立即丢弃。
        Ok((
            self.ws_addr,
            self.tcp_addr.filter(|_| self.tcp.is_some()),
            self.udp_addr.filter(|_| self.udp.is_some()),
        ))
    }
}

/// 多个 listener 一起绑定，只有 os error 的消息分不出是哪个端口冲突。
fn bind_failed(setting: &'static str, addr: SocketAddr) -> impl FnOnce(std::io::Error) -> String {
    move |error| format!("{setting} {addr} cannot be bound: {error}")
}
