use super::*;

use std::sync::atomic::AtomicUsize;

/// 串行解析时可解析的 seed 要等挂起的那个超时（seed.rs 的 SEED_LOOKUP_TIMEOUT，5s）才轮到。
const BEFORE_SEED_LOOKUP_TIMEOUT: Duration = Duration::from_secs(2);

async fn boot_with_lookup<Lookup, LookupFuture>(seeds: &[&str], lookup: Lookup) -> FabricHandle
where
    Lookup: Fn(String) -> LookupFuture + Send + Sync + 'static,
    LookupFuture: Future<Output = std::io::Result<Vec<SocketAddr>>> + Send + 'static,
{
    let mut config = FabricSettings::with_ephemeral_ports().unwrap();
    config.seeds = seeds.iter().map(ToString::to_string).collect();
    config.placement_quorum = 2;
    boot_inner_with_seed_lookup(
        config,
        CountingHandler::new(),
        true,
        Arc::new(|| true),
        Duration::from_millis(10),
        lookup,
    )
    .await
    .unwrap()
}

async fn boot_with_counted_lookup(
    seed: &'static str,
    addresses: Vec<SocketAddr>,
    attempts: Arc<AtomicUsize>,
) -> FabricHandle {
    boot_with_lookup(&[seed], move |_seed| {
        attempts.fetch_add(1, Ordering::SeqCst);
        let addresses = addresses.clone();
        async move { Ok(addresses) }
    })
    .await
}

async fn counting_decoy() -> (SocketAddr, Arc<AtomicUsize>) {
    let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let address = socket.local_addr().unwrap();
    let received = Arc::new(AtomicUsize::new(0));
    let count = received.clone();
    tokio::spawn(async move {
        let mut buffer = vec![0u8; 65536];
        while socket.recv_from(&mut buffer).await.is_ok() {
            count.fetch_add(1, Ordering::SeqCst);
        }
    });
    (address, received)
}

/// NXDOMAIN 或 CoreDNS 不可用时孤立节点只剩 /readyz 503，必须有计数能定位到 seed 解析。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn failed_seed_lookups_are_counted() {
    let isolated = boot_with_lookup(&["missing.invalid:7901"], |_seed| async {
        Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "NXDOMAIN",
        ))
    })
    .await;
    tokio::time::timeout(EVENT_LIMIT, async {
        while isolated
            .inner
            .metrics
            .seed_resolve_failures
            .load(Ordering::Relaxed)
            < 3
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("failed seed lookups were not counted");
    isolated.shutdown().await;
}

/// 一个 seed 的 resolver 挂起时，其余 seed 仍要在同一轮里收到 Syn。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hung_seed_lookup_does_not_hold_back_other_seeds() {
    let (address, received) = counting_decoy().await;
    let lookup = move |seed: String| async move {
        if seed.starts_with("hung") {
            std::future::pending::<()>().await;
        }
        Ok(vec![address])
    };
    let isolated = boot_with_lookup(&["hung.invalid:7901", "pods.invalid:7901"], lookup).await;
    tokio::time::timeout(BEFORE_SEED_LOOKUP_TIMEOUT, async {
        while received.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the resolvable seed waited behind the hung one");
    isolated.shutdown().await;
}

/// 挂起的系统 resolver 线程不可取消：每轮超时后都另起一次解析，线程数会按轮数累积。
/// 超时的解析留到下一轮继续等，每个 seed 至多一个在途解析。
#[tokio::test(start_paused = true)]
async fn a_hung_seed_lookup_is_reused_across_rounds() {
    use crate::handle::mesh::seed::SeedResolver;
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    let mut resolver = SeedResolver::new(move |_seed: String| {
        counted.fetch_add(1, Ordering::SeqCst);
        std::future::pending::<std::io::Result<Vec<SocketAddr>>>()
    });
    let seeds = ["a.invalid:7901".to_string(), "b.invalid:7901".to_string()];
    for _ in 0..3 {
        let mut round = resolver.round(&seeds);
        let mut timed_out = 0;
        while let Some((_, resolved)) = resolver.next(&mut round).await {
            assert!(resolved.is_none(), "a pending lookup cannot resolve");
            timed_out += 1;
        }
        assert_eq!(timed_out, seeds.len());
    }
    assert_eq!(calls.load(Ordering::SeqCst), seeds.len());
}

/// 端口 0 启动时只有实际绑定地址能告诉外部进程连哪里；它必须就是正在监听的那个端口。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bound_addresses_report_the_ports_actually_listening() {
    let handle = FabricHandle::boot(
        FabricSettings::with_ephemeral_ports().unwrap(),
        CountingHandler::new(),
    )
    .await
    .unwrap();
    let cluster = handle.cluster_bound().unwrap();
    let gossip = handle.gossip_bound().unwrap();
    assert_ne!(cluster.port(), 0);
    assert_ne!(gossip.port(), 0);
    assert_eq!(handle.cluster_advertise().unwrap().port(), cluster.port());
    assert_eq!(handle.gossip_advertise().unwrap().port(), gossip.port());
    tokio::net::TcpStream::connect(cluster).await.unwrap();
    handle.shutdown().await;

    let local = FabricHandle::local_only(CountingHandler::new()).await;
    assert_eq!((local.cluster_bound(), local.gossip_bound()), (None, None));
    local.shutdown().await;
}

/// 系统 resolver 走独立线程，解析结果原样带回。
#[tokio::test]
async fn the_system_seed_lookup_resolves_a_literal_address() {
    let resolved = crate::handle::mesh::seed::system_seed_lookup("127.0.0.1:7901".to_string())
        .await
        .unwrap();
    assert_eq!(
        resolved,
        vec!["127.0.0.1:7901".parse::<SocketAddr>().unwrap()]
    );
}

async fn wait_for_seed_ticks(handle: &FabricHandle, ticks: u64) {
    tokio::time::timeout(EVENT_LIMIT, async {
        while handle.inner.seed_refresh_ticks.load(Ordering::SeqCst) < ticks {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the seed refresh loop stopped ticking");
}

/// 集群形成后 hostname seed 降到 60 秒一轮；继续按 gossip 节奏跑就是每个进程
/// 对 seed 解析出的全部地址做 DNS 查询并发 Syn，负载随 N^2 增长。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn seed_refresh_stops_once_membership_has_a_peer() {
    let first = FabricHandle::boot(
        FabricSettings::with_ephemeral_ports().unwrap(),
        CountingHandler::new(),
    )
    .await
    .unwrap();
    let attempts = Arc::new(AtomicUsize::new(0));
    let seed = first.gossip_advertise().unwrap();
    let second = boot_with_counted_lookup("seed.invalid:7901", vec![seed], attempts.clone()).await;
    tokio::time::timeout(EVENT_LIMIT, async {
        while first.session_count() != 1
            || second.session_count() != 1
            || second.inner.members.load().is_empty()
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the seeded pair did not form membership");
    // 计数在读成员表之前加一：读数之后的下一轮必定看到已组建的成员，此前一轮的 lookup 也已计入。
    let first_formed_tick = second.inner.seed_refresh_ticks.load(Ordering::SeqCst) + 1;
    wait_for_seed_ticks(&second, first_formed_tick).await;
    let formed = attempts.load(Ordering::SeqCst);
    wait_for_seed_ticks(&second, first_formed_tick + 3).await;
    assert_eq!(
        attempts.load(Ordering::SeqCst),
        formed,
        "seed lookups kept running after membership formed"
    );
    first.shutdown().await;
    second.shutdown().await;
}

/// headless Service 这类 seed 会解析出全部 Pod 地址，每轮只需要联络其中一个；
/// 轮换地址是为了第一个地址恰好是死 Pod 时下一轮还能换到活的。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_isolated_process_sends_one_seed_syn_per_resolved_seed() {
    let decoys = [
        Arc::new(tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap()),
        Arc::new(tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap()),
    ];
    let received = [Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0))];
    for (socket, count) in decoys.iter().zip(&received) {
        let (socket, count) = (socket.clone(), count.clone());
        tokio::spawn(async move {
            let mut buffer = vec![0u8; 65536];
            while socket.recv_from(&mut buffer).await.is_ok() {
                count.fetch_add(1, Ordering::SeqCst);
            }
        });
    }
    let addresses = decoys
        .iter()
        .map(|socket| socket.local_addr().unwrap())
        .collect();
    let attempts = Arc::new(AtomicUsize::new(0));
    let isolated = boot_with_counted_lookup("pods.invalid:7901", addresses, attempts.clone()).await;
    tokio::time::timeout(EVENT_LIMIT, async {
        while attempts.load(Ordering::SeqCst) < 20
            || received
                .iter()
                .any(|count| count.load(Ordering::SeqCst) == 0)
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("resolved seed addresses were not rotated across lookups");
    // 每个 Syn 都出自更早的一次 lookup，所以先读 Syn 再读 lookup 次数，上界随时成立。
    let syns: Vec<usize> = received
        .iter()
        .map(|count| count.load(Ordering::SeqCst))
        .collect();
    let lookups = attempts.load(Ordering::SeqCst);
    assert!(
        syns.iter().sum::<usize>() <= lookups,
        "{syns:?} Syn for {lookups} seed lookups"
    );
    isolated.shutdown().await;
}
