mod conflict_and_ghost;
mod failover_and_shutdown;
mod listener_and_roles;

use kxed_core::testing::EVENT_LIMIT;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

/// 可控 TCP 透明代理：用于模拟客户端闪断而服务端 TCP 半开幽灵连接、以及全静默黑洞半开（不回 Pong）。
pub(super) struct FaultyTcpProxy {
    addr: SocketAddr,
    drop_client_signal: Arc<Notify>,
    blackhole: Arc<AtomicBool>,
    pub(super) upstream_closed: Arc<Notify>,
    stop: CancellationToken,
}

impl FaultyTcpProxy {
    pub(super) async fn start(target: SocketAddr) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind proxy listener");
        let addr = listener.local_addr().expect("proxy local addr");
        let drop_client_signal = Arc::new(Notify::new());
        let blackhole = Arc::new(AtomicBool::new(false));
        let upstream_closed = Arc::new(Notify::new());
        let stop = CancellationToken::new();

        let accept_stop = stop.clone();
        let drop_sig = Arc::clone(&drop_client_signal);
        let bh = Arc::clone(&blackhole);
        let up_closed = Arc::clone(&upstream_closed);
        tokio::spawn(async move {
            loop {
                let accepted = tokio::select! {
                    () = accept_stop.cancelled() => break,
                    res = listener.accept() => res,
                };
                let Ok((client_tcp, _)) = accepted else {
                    break;
                };
                let Ok(server_tcp) = TcpStream::connect(target).await else {
                    continue;
                };
                let conn_stop = accept_stop.clone();
                let conn_drop = Arc::clone(&drop_sig);
                let conn_bh = Arc::clone(&bh);
                let conn_up_closed = Arc::clone(&up_closed);
                tokio::spawn(async move {
                    let _ = client_tcp.set_nodelay(true);
                    let _ = server_tcp.set_nodelay(true);
                    let (mut c_rd, mut c_wr) = client_tcp.into_split();
                    let (mut s_rd, mut s_wr) = server_tcp.into_split();

                    let bh_c2s = Arc::clone(&conn_bh);
                    let bh_s2c = Arc::clone(&conn_bh);
                    let drop_wait = conn_drop.notified();
                    tokio::pin!(drop_wait);
                    drop_wait.as_mut().enable();

                    let mut c_buf = vec![0u8; 8192];
                    let mut s_buf = vec![0u8; 8192];
                    let mut hold_server_half_open = false;

                    loop {
                        tokio::select! {
                            biased;
                            () = conn_stop.cancelled() => return,
                            () = &mut drop_wait => {
                                // 切断客户端侧 TCP 让客户端立刻重连，但故意保留服务端侧 socket 半开
                                hold_server_half_open = true;
                                break;
                            }
                            res = c_rd.read(&mut c_buf) => {
                                match res {
                                    Ok(0) | Err(_) => break,
                                    Ok(n) => {
                                        if !bh_c2s.load(Ordering::Acquire)
                                            && s_wr.write_all(&c_buf[..n]).await.is_err()
                                        {
                                            break;
                                        }
                                    }
                                }
                            }
                            res = s_rd.read(&mut s_buf) => {
                                match res {
                                    Ok(0) | Err(_) => {
                                        conn_up_closed.notify_waiters();
                                        return;
                                    }
                                    Ok(n) => {
                                        if !bh_s2c.load(Ordering::Acquire)
                                            && c_wr.write_all(&s_buf[..n]).await.is_err()
                                        {
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                    }

                    drop(c_rd);
                    drop(c_wr);
                    if hold_server_half_open {
                        // 持续持有服务端 TCP 连接但不写回任何字节，直到服务端主动关闭它或测试结束
                        let mut drain_buf = [0u8; 256];
                        loop {
                            tokio::select! {
                                () = conn_stop.cancelled() => break,
                                res = s_rd.read(&mut drain_buf) => {
                                    match res {
                                        Ok(0) | Err(_) => {
                                            conn_up_closed.notify_waiters();
                                            break;
                                        }
                                        Ok(_) => {}
                                    }
                                }
                            }
                        }
                    }
                    drop(s_rd);
                    drop(s_wr);
                });
            }
        });

        Self {
            addr,
            drop_client_signal,
            blackhole,
            upstream_closed,
            stop,
        }
    }

    pub(super) fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// 断开客户端侧连接以触发客户端同 dial_slot 重连，同时保留服务端旧连接半开。
    pub(super) fn drop_client_keep_server_half_open(&self) {
        self.drop_client_signal.notify_waiters();
    }

    /// 将转发进入黑洞模式：双向丢弃全部字节但不关 TCP，模拟崩溃半开且不回 Pong。
    pub(super) fn enable_blackhole(&self) {
        self.blackhole.store(true, Ordering::Release);
    }

    pub(super) fn shutdown(&self) {
        self.stop.cancel();
    }
}

pub(super) async fn raw_http_request(addr: SocketAddr, request: &str) -> String {
    let mut stream = TcpStream::connect(addr).await.expect("connect tcp");
    stream
        .write_all(request.as_bytes())
        .await
        .expect("write raw request");
    let mut resp = Vec::new();
    let _ = tokio::time::timeout(EVENT_LIMIT, stream.read_to_end(&mut resp)).await;
    String::from_utf8_lossy(&resp).into_owned()
}
