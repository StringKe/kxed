use std::net::SocketAddr;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Pass,
    Hold,
    Down,
    Stop,
}

pub struct Proxy {
    pub address: SocketAddr,
    commands: mpsc::Sender<(Mode, oneshot::Sender<()>)>,
    task: Option<JoinHandle<()>>,
}

impl Proxy {
    pub async fn start(target: SocketAddr) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (commands, mut receiver) = mpsc::channel::<(Mode, oneshot::Sender<()>)>(1);
        let task = tokio::spawn(async move {
            let mut mode = Mode::Pass;
            let mut connection: Option<(TcpStream, TcpStream)> = None;
            loop {
                tokio::select! {
                    command = receiver.recv() => {
                        let Some((next, applied)) = command else { break };
                        mode = next;
                        if matches!(mode, Mode::Down | Mode::Stop) {
                            connection.take();
                        }
                        let _ = applied.send(());
                        if mode == Mode::Stop {
                            break;
                        }
                    }
                    incoming = listener.accept(), if connection.is_none() => {
                        let (incoming, _) = incoming.unwrap();
                        if mode != Mode::Down {
                            let upstream = TcpStream::connect(target).await.unwrap();
                            connection = Some((incoming, upstream));
                        }
                    }
                    _ = async {
                        let (incoming, upstream) = connection.as_mut().unwrap();
                        let _ = tokio::io::copy_bidirectional(incoming, upstream).await;
                    }, if mode == Mode::Pass && connection.is_some() => {
                        connection.take();
                    }
                }
            }
        });
        Self {
            address,
            commands,
            task: Some(task),
        }
    }

    pub async fn set(&self, mode: Mode) {
        let (applied, observed) = oneshot::channel();
        self.commands.send((mode, applied)).await.unwrap();
        observed.await.unwrap();
    }

    pub async fn shutdown(&mut self) {
        self.set(Mode::Stop).await;
        self.task.take().unwrap().await.unwrap();
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}
