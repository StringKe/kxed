use super::support::{connect, payload, read_frame, runtime_config, text, write_frame, IO_LIMIT};
use crate::load::{CallFuture, Client, Outcome, Target};
use kxed::{App, AppErr, Tcp, TcpService};
use std::net::SocketAddr;
use tokio::net::{TcpListener, TcpStream};

const PAYLOAD_BYTES: usize = 64;

/// kxed 模式经业务 TCP handler 回显；tokio 模式是同样帧格式的裸 `TcpListener` 回显，只差框架的连接管理、framer 与写入队列。
pub(super) async fn setup(mode: String) -> Result<Target, String> {
    let (addr, stop): (SocketAddr, crate::load::StopFuture) = match mode.as_str() {
        "kxed" => {
            let running = App::new()
                .runtime_config(runtime_config(&[])?)
                .tcp(
                    "main",
                    TcpService::new(|mut tcp: Tcp| async move {
                        while let Some(frame) = tcp.recv().await? {
                            if tcp.send_bytes(frame).is_err() {
                                break;
                            }
                        }
                        Ok::<(), AppErr>(())
                    }),
                )
                .start()
                .await
                .map_err(text)?;
            let addr = running
                .tcp_addr("main")
                .ok_or("business TCP listener is disabled")?;
            (
                addr,
                Box::pin(async move { running.shutdown().await.map_err(text) }),
            )
        }
        "tokio" => {
            let listener = TcpListener::bind("127.0.0.1:0").await.map_err(text)?;
            let addr = listener.local_addr().map_err(text)?;
            let server = tokio::spawn(async move {
                while let Ok((stream, _)) = listener.accept().await {
                    tokio::spawn(echo(stream));
                }
            });
            (
                addr,
                Box::pin(async move {
                    server.abort();
                    Ok(())
                }),
            )
        }
        other => return Err(format!("S7 has no mode {other}")),
    };
    Ok(Target::new(
        move || {
            Box::pin(async move {
                Ok(Box::new(Echo {
                    stream: connect(addr).await?,
                    sequence: 0,
                    buffer: Vec::new(),
                }) as Box<dyn Client>)
            })
        },
        stop,
    ))
}

async fn echo(mut stream: TcpStream) {
    let _ = stream.set_nodelay(true);
    let mut buffer = Vec::new();
    while read_frame(&mut stream, &mut buffer).await.is_ok() {
        if write_frame(&mut stream, &buffer).await.is_err() {
            break;
        }
    }
}

struct Echo {
    stream: TcpStream,
    sequence: u64,
    buffer: Vec<u8>,
}

impl Client for Echo {
    fn call(&mut self) -> CallFuture<'_> {
        Box::pin(async move {
            self.sequence += 1;
            let request = payload(self.sequence, PAYLOAD_BYTES);
            let exchange = async {
                write_frame(&mut self.stream, &request).await?;
                read_frame(&mut self.stream, &mut self.buffer).await
            };
            tokio::time::timeout(IO_LIMIT, exchange)
                .await
                .map_err(|_| "echo timed out".to_string())?
                .map_err(text)?;
            if self.buffer != request {
                return Err(format!("echo {} returned a different frame", self.sequence));
            }
            Ok(Outcome::Accepted)
        })
    }
}
