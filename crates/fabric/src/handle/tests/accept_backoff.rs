//! 压低 fd 上限会波及同进程的其他用例，所以只在子进程里跑这一个用例。
// 压低 RLIMIT_NOFILE 只有 libc FFI。
#![allow(unsafe_code)]
use super::*;

const CHILD: &str = "KXED_FABRIC_ACCEPT_BACKOFF_CHILD";
const TEST: &str =
    "handle::tests::accept_backoff::an_accept_failure_backs_off_and_the_listener_recovers";

/// 软上限压低后用 `/dev/null` 占满，listener 为新连接分配 fd 时只能得到 EMFILE。
struct Exhausted {
    held: Vec<std::fs::File>,
    limit: libc::rlimit,
}

impl Exhausted {
    fn new() -> Self {
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        assert_eq!(
            unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) },
            0
        );
        let lowered = libc::rlimit {
            rlim_cur: limit.rlim_cur.min(1024),
            rlim_max: limit.rlim_max,
        };
        assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &lowered) }, 0);
        let mut held = Vec::new();
        while let Ok(file) = std::fs::File::open("/dev/null") {
            held.push(file);
        }
        Self { held, limit }
    }
}

impl Drop for Exhausted {
    fn drop(&mut self) {
        self.held.clear();
        unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &self.limit) };
    }
}

#[test]
fn an_accept_failure_backs_off_and_the_listener_recovers() {
    if std::env::var_os(CHILD).is_some() {
        return exhausted_accept();
    }
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([TEST, "--exact", "--nocapture"])
        .env(CHILD, "1")
        .status()
        .unwrap();
    assert!(status.success());
}

fn exhausted_accept() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let config = FabricConfig::with_ephemeral_ports().expect("ephemeral config");
        let handle = FabricHandle::boot(config, Arc::new(EchoHandler))
            .await
            .expect("boot");
        let addr = handle.cluster_advertise().expect("cluster listener");
        let mut exhausted = Exhausted::new();
        exhausted.held.pop();
        let starved = tokio::net::TcpStream::connect(addr)
            .await
            .expect("the client takes the last free descriptor");
        tokio::time::sleep(Duration::from_millis(1_500)).await;
        let errors = handle.inner.metrics.accept_error.load(Ordering::Relaxed);
        assert!(
            (1..=3).contains(&errors),
            "{errors} accept errors within 1.5s"
        );
        assert_eq!(handle.inner.accepted_connections.load(Ordering::Relaxed), 0);

        drop(exhausted);
        // 内核可能在 EMFILE 时丢弃积压的那条连接，合同是 listener 之后仍接受新连接。
        let mut clients = vec![starved];
        tokio::time::timeout(Duration::from_secs(5), async {
            while handle.inner.accepted_connections.load(Ordering::Relaxed) == 0 {
                if let Ok(client) = tokio::net::TcpStream::connect(addr).await {
                    clients.push(client);
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .expect("the Fabric listener stopped accepting after descriptors were freed");
        drop(clients);
        handle.shutdown().await;
    });
}
