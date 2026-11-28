use super::*;

/// direct 构造的 `FabricSettings` 绕过 config source 的全部 fail-closed 判据。
/// 断言的是 `boot` 的返回结果，不是源码里存在某个函数。
async fn boot_result(config: FabricSettings) -> Result<FabricHandle, FabricConfigError> {
    boot_inner(config, Arc::new(EchoHandler), false, Arc::new(|| true)).await
}

fn seeded_config() -> FabricSettings {
    let mut config = FabricSettings::with_ephemeral_ports().expect("ephemeral config");
    config.seeds = vec!["127.0.0.1:7901".to_string()];
    config
}

#[tokio::test]
async fn boot_refuses_a_seeded_config_that_kept_a_quorum_of_one() {
    let mut config = seeded_config();
    config.placement_quorum = 1;
    let error = boot_result(config).await.err().expect("必须拒绝启动");
    assert!(error.to_string().contains("must be >= 2"), "{error}");

    let mut config = seeded_config();
    config.placement_quorum = 2;
    let handle = boot_result(config).await.expect("合法配置仍然启动");
    handle.shutdown().await;
}

/// `seeds` 为空的进程也可能被对端当作 seed 主动 gossip 进来，对它强制 quorum=1 会把合法的被动接入节点判错；那半条规则只在 config source 层成立。
#[tokio::test]
async fn boot_keeps_accepting_a_seedless_config_with_a_larger_quorum() {
    let mut config = FabricSettings::with_ephemeral_ports().expect("ephemeral config");
    config.placement_quorum = 2;
    let handle = boot_result(config).await.expect("被动接入节点必须能启动");
    handle.shutdown().await;
}

fn psk_config(secret: &str) -> FabricSettings {
    let mut config = FabricSettings::with_ephemeral_ports().expect("ephemeral config");
    config.psk = Some(crate::fabric::FabricPsk::new(
        kxed_core::SecretString::from(secret),
    ));
    config
}

#[tokio::test]
async fn boot_refuses_a_psk_below_the_configured_minimum() {
    let short = "s".repeat(crate::fabric::MIN_PSK_BYTES - 1);
    let error = boot_result(psk_config(&short))
        .await
        .err()
        .expect("必须拒绝启动");
    assert!(error.to_string().contains("at least 32 bytes"), "{error}");
    assert!(!error.to_string().contains(&short), "{error}");
}

#[tokio::test]
async fn boot_accepts_a_psk_of_exactly_the_minimum_length() {
    let exact = "k".repeat(crate::fabric::MIN_PSK_BYTES);
    let handle = boot_result(psk_config(&exact))
        .await
        .expect("32 字节必须启动");
    handle.shutdown().await;
}

/// 下限按 UTF-8 字节计而不是字符数：字符不足 32 个但字节够的口令启动，31 字节的拒绝。
#[tokio::test]
async fn boot_counts_the_psk_minimum_in_utf8_bytes() {
    let multibyte = format!("{}{}", "a".repeat(crate::fabric::MIN_PSK_BYTES - 1), "密");
    assert_eq!(multibyte.chars().count(), crate::fabric::MIN_PSK_BYTES);
    let handle = boot_result(psk_config(&multibyte))
        .await
        .expect("34 字节必须启动");
    handle.shutdown().await;

    let short = format!(
        "{}{}",
        "a".repeat(crate::fabric::MIN_PSK_BYTES - 12),
        "密钥密钥"
    );
    assert_eq!(short.chars().count(), crate::fabric::MIN_PSK_BYTES - 8);
    assert_eq!(short.len(), crate::fabric::MIN_PSK_BYTES);
    let handle = boot_result(psk_config(&short))
        .await
        .expect("32 字节必须启动");
    handle.shutdown().await;

    let below = format!("{}{}", "a".repeat(crate::fabric::MIN_PSK_BYTES - 7), "钥钥");
    assert_eq!(below.len(), crate::fabric::MIN_PSK_BYTES - 1);
    let error = boot_result(psk_config(&below))
        .await
        .err()
        .expect("31 字节必须拒绝");
    assert!(error.to_string().contains("at least 32 bytes"), "{error}");
}

#[tokio::test]
async fn boot_checks_deletion_grace_against_the_replay_retention() {
    for seconds in [0, 59, 4201] {
        let mut config = FabricSettings::with_ephemeral_ports().unwrap();
        config.detector.deletion_grace = Duration::from_secs(seconds);
        let checked = config.validate_for_boot().unwrap_err().to_string();
        let started = boot_result(config)
            .await
            .err()
            .expect("必须拒绝启动")
            .to_string();
        assert_eq!(checked, started);
        assert!(
            started.contains("fabric.detector.deletion_grace"),
            "{started}"
        );
        assert!(!started.contains(&seconds.to_string()), "{started}");
    }
    let mut config = FabricSettings::with_ephemeral_ports().unwrap();
    config.detector.deletion_grace = Duration::from_secs(4200);
    let handle = boot_result(config).await.expect("上边界必须启动");
    handle.shutdown().await;
}

#[tokio::test]
async fn boot_refuses_detector_values_outside_the_supported_range() {
    let mut config = FabricSettings::with_ephemeral_ports().expect("ephemeral config");
    config.detector.gossip_interval = Duration::from_millis(10);
    let error = boot_result(config).await.err().expect("必须拒绝启动");
    assert!(
        error
            .to_string()
            .contains("fabric.detector.gossip_interval"),
        "{error}"
    );
}

/// 退休 session 的清理上界必须小于进程 shutdown deadline，越界值在 boot 就要挡住，否则关停会被一条已经无人等待的 session 拖到超时。
#[tokio::test]
async fn boot_refuses_a_retire_timeout_outside_the_supported_range() {
    let mut config = FabricSettings::with_ephemeral_ports().expect("ephemeral config");
    config.retire_timeout = Duration::from_millis(30);
    let error = boot_result(config).await.err().expect("必须拒绝启动");
    assert!(
        error.to_string().contains("fabric.session.retire_timeout"),
        "{error}"
    );
    assert!(!error.to_string().contains("30"), "{error}");

    let mut config = FabricSettings::with_ephemeral_ports().expect("ephemeral config");
    config.retire_timeout = Duration::from_millis(200);
    let handle = boot_result(config).await.expect("范围内的值仍然启动");
    handle.shutdown().await;
}

/// 清理上界由 `retire_timeout` 控制：配置为 200ms 的进程在该上界内回收被替换的 session。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_configured_retire_timeout_bounds_replaced_session_cleanup() {
    let left = short_retire_handle().await;
    let right = short_retire_handle().await;
    assert_eq!(left.inner.retire_timeout, Duration::from_millis(200));
    connect_direct(&left, &right).await.unwrap();
    connect_direct(&left, &right).await.unwrap();
    tokio::time::timeout(EVENT_LIMIT, async {
        while !left.inner.retired_sessions.lock().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("被替换的 session 没有在配置的上界内被回收");
    left.shutdown().await;
    right.shutdown().await;
}

async fn short_retire_handle() -> FabricHandle {
    let mut config = FabricSettings::with_ephemeral_ports().expect("ephemeral config");
    config.retire_timeout = Duration::from_millis(200);
    boot_inner(config, CountingHandler::new(), false, Arc::new(|| true))
        .await
        .expect("short retire fabric")
}

#[tokio::test]
async fn boot_refuses_an_unspecified_advertise_address() {
    let mut config = FabricSettings::with_ephemeral_ports().expect("ephemeral config");
    config.cluster_advertise = "0.0.0.0:7900".parse().unwrap();
    assert!(boot_result(config).await.is_err());
}

/// mesh 的定向 gossip 节奏必须跟着配置走，否则改了间隔而推送仍是固定 500ms。
#[test]
fn mesh_gossip_cadence_follows_the_configured_interval() {
    assert_eq!(gossip_ticks(Duration::from_millis(500)), 5);
    assert_eq!(gossip_ticks(Duration::from_millis(1000)), 10);
    assert_eq!(gossip_ticks(Duration::from_millis(50)), 1);
}
