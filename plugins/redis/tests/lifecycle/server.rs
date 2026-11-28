use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::tcp::OwnedReadHalf;
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

#[derive(Default)]
struct Behaviour {
    failing_ping: AtomicBool,
    silent: AtomicBool,
    holding_reads: AtomicBool,
    replica: AtomicBool,
    replica_below: AtomicUsize,
    hold_first: AtomicUsize,
    close_first: AtomicUsize,
    accepted: AtomicUsize,
    open: AtomicUsize,
    info: AtomicUsize,
    gets: AtomicUsize,
    list: Mutex<Vec<String>>,
}

/// 只实现 Fred 建连握手、PING 与 QUIT 的最小 RESP2 服务端，用来驱动真实 Fred pool 的故障路径。
pub struct FakeRedis {
    url: String,
    behaviour: Arc<Behaviour>,
    tasks: Arc<Mutex<Vec<JoinHandle<()>>>>,
}

impl FakeRedis {
    pub async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("redis://{}", listener.local_addr().unwrap());
        let behaviour = Arc::new(Behaviour::default());
        let tasks = Arc::new(Mutex::new(Vec::new()));
        let accept = tokio::spawn(accept(listener, behaviour.clone(), tasks.clone()));
        tasks.lock().unwrap().push(accept);
        Self {
            url,
            behaviour,
            tasks,
        }
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn fail_ping(&self, failing: bool) {
        self.behaviour.failing_ping.store(failing, Ordering::SeqCst);
    }

    /// 暂停读取 socket：客户端写满发送缓冲后，它的写入方停在 socket 上，command channel 随之积满。
    pub fn hold_reads(&self, holding: bool) {
        self.behaviour
            .holding_reads
            .store(holding, Ordering::SeqCst);
    }

    /// 只让最早建立的 `count` 个连接停止读取，其余连接照常应答；0 表示恢复。
    pub fn hold_first_connections(&self, count: usize) {
        self.behaviour.hold_first.store(count, Ordering::SeqCst);
    }

    /// 最早建立的 `count` 个连接读到第一条命令后不回复直接关闭，如同端口代理已接受连接而节点尚未就绪。
    pub fn close_first_handshakes(&self, count: usize) {
        self.behaviour.close_first.store(count, Ordering::SeqCst);
    }

    /// 模拟 REPLICAOF 降级：PING 照常成功，INFO replication 报告 `role:slave`。
    pub fn become_replica(&self, replica: bool) {
        self.behaviour.replica.store(replica, Ordering::SeqCst);
    }

    /// 模拟 DNS 故障转移：已建连接留在降级的旧主节点上报告 `role:slave`，此后新建的连接落到新主节点。
    pub fn fail_over_to_new_primary(&self) {
        let accepted = self.behaviour.accepted.load(Ordering::SeqCst);
        self.behaviour
            .replica_below
            .store(accepted, Ordering::SeqCst);
    }

    pub fn go_silent(&self) {
        self.behaviour.silent.store(true, Ordering::SeqCst);
    }

    pub fn accepted_connections(&self) -> usize {
        self.behaviour.accepted.load(Ordering::SeqCst)
    }

    pub fn open_connections(&self) -> usize {
        self.behaviour.open.load(Ordering::SeqCst)
    }

    /// 已应答的 INFO 次数；只有健康探测发 INFO，它是探测轮数的见证。
    pub fn info_replies(&self) -> usize {
        self.behaviour.info.load(Ordering::SeqCst)
    }

    /// 已读到的 GET 条数，静默时也计数；健康探测不发 GET，它是用例命令已写到服务端的见证。
    pub fn gets_read(&self) -> usize {
        self.behaviour.gets.load(Ordering::SeqCst)
    }

    /// 断开已建连接但保留 listener：重连能建立 TCP，握手却等不到回复。
    pub fn stall_reconnects(&self) {
        self.go_silent();
        for task in self.tasks.lock().unwrap().drain(1..) {
            task.abort();
        }
    }

    /// `LRANGE` 对任意 key 都回这组元素组成的 RESP2 数组；`GET` 回 key 本身。
    pub fn serve_list(&self, items: &[&str]) {
        *self.behaviour.list.lock().unwrap() = items.iter().map(|item| item.to_string()).collect();
    }

    /// 关闭 listener 与全部已建连接，之后的重连都会被拒绝。
    pub fn kill(&self) {
        for task in self.tasks.lock().unwrap().drain(..) {
            task.abort();
        }
    }
}

impl Drop for FakeRedis {
    fn drop(&mut self) {
        self.kill();
    }
}

async fn accept(
    listener: TcpListener,
    behaviour: Arc<Behaviour>,
    tasks: Arc<Mutex<Vec<JoinHandle<()>>>>,
) {
    while let Ok((stream, _)) = listener.accept().await {
        let index = behaviour.accepted.fetch_add(1, Ordering::SeqCst);
        behaviour.open.fetch_add(1, Ordering::SeqCst);
        let connection = tokio::spawn(serve(stream, OpenConnection(behaviour.clone()), index));
        tasks.lock().unwrap().push(connection);
    }
}

struct OpenConnection(Arc<Behaviour>);

impl Drop for OpenConnection {
    fn drop(&mut self) {
        self.0.open.fetch_sub(1, Ordering::SeqCst);
    }
}

/// 命令读出前后都要检查：已阻塞在读上的连接否则会先应答下一条命令，黑洞不彻底。
async fn wait_while_held(behaviour: &Behaviour, index: usize) {
    while behaviour.holding_reads.load(Ordering::SeqCst)
        || index < behaviour.hold_first.load(Ordering::SeqCst)
    {
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
}

async fn serve(stream: TcpStream, connection: OpenConnection, index: usize) {
    let behaviour = connection.0.clone();
    let (read, mut write) = stream.into_split();
    let mut reader = BufReader::new(read);
    loop {
        wait_while_held(&behaviour, index).await;
        let Some(command) = read_command(&mut reader).await else {
            return;
        };
        wait_while_held(&behaviour, index).await;
        if index < behaviour.close_first.load(Ordering::SeqCst) {
            return;
        }
        let name = command.first().map(|part| part.to_ascii_uppercase());
        if name.as_deref() == Some("GET") {
            behaviour.gets.fetch_add(1, Ordering::SeqCst);
        }
        if behaviour.silent.load(Ordering::SeqCst) {
            continue;
        }
        let reply = match name.as_deref() {
            Some("PING") if behaviour.failing_ping.load(Ordering::SeqCst) => {
                b"-ERR injected ping failure\r\n".to_vec()
            }
            Some("PING") => b"+PONG\r\n".to_vec(),
            Some("QUIT") => {
                let _ = write.write_all(b"+OK\r\n").await;
                return;
            }
            Some("CLIENT")
                if command
                    .get(1)
                    .is_some_and(|arg| arg.eq_ignore_ascii_case("ID")) =>
            {
                b":1\r\n".to_vec()
            }
            Some("INFO")
                if behaviour.replica.load(Ordering::SeqCst)
                    || index < behaviour.replica_below.load(Ordering::SeqCst) =>
            {
                bulk("redis_version:7.2.4\r\nrole:slave\r\n")
            }
            Some("INFO") => bulk("redis_version:7.2.4\r\nrole:master\r\n"),
            Some("GET") => bulk(command.get(1).map_or("", String::as_str)),
            Some("LRANGE") => {
                let items = behaviour.list.lock().unwrap().clone();
                let mut reply = format!("*{}\r\n", items.len()).into_bytes();
                for item in &items {
                    reply.extend(bulk(item));
                }
                reply
            }
            _ => b"+OK\r\n".to_vec(),
        };
        if write.write_all(&reply).await.is_err() {
            return;
        }
        if name.as_deref() == Some("INFO") {
            behaviour.info.fetch_add(1, Ordering::SeqCst);
        }
    }
}

fn bulk(value: &str) -> Vec<u8> {
    format!("${}\r\n{value}\r\n", value.len()).into_bytes()
}

async fn read_command(reader: &mut BufReader<OwnedReadHalf>) -> Option<Vec<String>> {
    let mut line = String::new();
    if reader.read_line(&mut line).await.ok()? == 0 {
        return None;
    }
    let count: usize = line.trim_end().strip_prefix('*')?.parse().ok()?;
    let mut parts = Vec::with_capacity(count);
    for _ in 0..count {
        line.clear();
        reader.read_line(&mut line).await.ok()?;
        let len: usize = line.trim_end().strip_prefix('$')?.parse().ok()?;
        let mut payload = vec![0; len + 2];
        reader.read_exact(&mut payload).await.ok()?;
        payload.truncate(len);
        parts.push(String::from_utf8(payload).ok()?);
    }
    Some(parts)
}
