use super::*;

use std::sync::atomic::AtomicUsize;

async fn boot_with_counted_lookup(
    seed: &'static str,
    addresses: Vec<SocketAddr>,
    attempts: Arc<AtomicUsize>,
) -> FabricHandle {
    let mut config = FabricConfig::with_ephemeral_ports().unwrap();
    config.seeds = vec![seed.to_string()];
    config.placement_quorum = 2;
    boot_inner_with_seed_lookup(
        config,
        CountingHandler::new(),
        true,
        Arc::new(|| true),
        Duration::from_millis(10),
        move |_seed| {
            attempts.fetch_add(1, Ordering::SeqCst);
            let addresses = addresses.clone();
            async move { addresses }
        },
    )
    .await
    .unwrap()
}

/// 集群形成后 seed 联络交给 chitchat 自己的轮次；这条循环继续跑就是每个进程
/// 按 gossip 节奏对 seed 解析出的全部地址做 DNS 查询并发 Syn，负载随 N^2 增长。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn seed_refresh_stops_once_membership_has_a_peer() {
    let first = FabricHandle::boot(
        FabricConfig::with_ephemeral_ports().unwrap(),
        CountingHandler::new(),
    )
    .await
    .unwrap();
    let attempts = Arc::new(AtomicUsize::new(0));
    let seed = first.gossip_advertise().unwrap();
    let second = boot_with_counted_lookup("seed.invalid:7901", vec![seed], attempts.clone()).await;
    tokio::time::timeout(Duration::from_secs(5), async {
        while first.session_count() != 1
            || second.session_count() != 1
            || second.inner.members.load().is_empty()
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the seeded pair did not form membership");
    tokio::time::sleep(Duration::from_millis(50)).await;
    let formed = attempts.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(300)).await;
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
    tokio::time::timeout(Duration::from_secs(5), async {
        while attempts.load(Ordering::SeqCst) < 20 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("an isolated process stopped refreshing its seed");
    tokio::time::sleep(Duration::from_millis(50)).await;
    let syns: Vec<usize> = received
        .iter()
        .map(|count| count.load(Ordering::SeqCst))
        .collect();
    let lookups = attempts.load(Ordering::SeqCst);
    assert!(
        syns.iter().sum::<usize>() <= lookups,
        "{syns:?} Syn for {lookups} seed lookups"
    );
    assert!(
        syns.iter().all(|count| *count > 0),
        "resolved seed addresses were not rotated: {syns:?}"
    );
    isolated.shutdown().await;
}
