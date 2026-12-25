use crate::support;

use kxed_runtime::task::{
    CronOccurrenceCursor, CronOwnership, CronScheduleError, TaskService, TaskSettings,
};
use std::sync::Arc;
use std::time::Duration;
use support::cron::scripted::StallFirstAnnounce;
use support::cron::{PeerPlacement, every_second, service_with};
use support::{EchoTask, settle};

fn skipped_total(metrics: &str) -> u64 {
    support::cron::metric_value(
        metrics,
        "kxed_task_cron_occurrence_total{outcome=\"skipped\"} ",
    )
}

fn settings(schedules: usize) -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.cron_schedules = schedules;
    settings.cron_occurrences = 8;
    settings.admission_timeout = Duration::from_millis(200);
    settings.control_timeout = Some(Duration::from_millis(200));
    settings
}

/// `schedule_cron` 返回前已将模板同步到各调度成员，保证 HRW 选出的持有者手上有对应记录并按期触发。
#[tokio::test]
async fn a_new_schedule_lands_on_the_peer_and_fires_there() {
    let peer = Arc::new(TaskService::new(settings(4)).unwrap());
    peer.register_normal::<EchoTask>().unwrap();
    let placement = PeerPlacement::new(peer.clone(), CronOwnership::Foreign);
    let source = service_with(settings(4), placement);
    source.register_normal::<EchoTask>().unwrap();

    let handle = source
        .schedule_cron(every_second(), EchoTask(vec![1]))
        .await
        .unwrap();
    let landed = peer
        .lookup_cron::<EchoTask>(handle.id())
        .await
        .expect("宣告过的 schedule 必须以同一个内容派生 id 落在对端");

    tokio::time::sleep(Duration::from_millis(1_200)).await;
    settle().await;

    assert!(
        !landed
            .occurrences(CronOccurrenceCursor::Start, 32)
            .await
            .unwrap()
            .is_empty(),
        "对端持有 record 才能作为 owner 触发"
    );
    assert!(
        handle
            .occurrences(CronOccurrenceCursor::Start, 32)
            .await
            .unwrap()
            .is_empty()
    );
    source.shutdown().await.unwrap();
    peer.as_ref().shutdown().await.unwrap();
}

/// 重复宣告按内容派生 id 幂等落地，不新建第二条记录，也不额外占用计划槽位。
#[tokio::test]
async fn re_announcing_the_same_template_consumes_no_extra_capacity() {
    let peer = Arc::new(TaskService::new(settings(2)).unwrap());
    peer.register_normal::<EchoTask>().unwrap();
    let placement = PeerPlacement::new(peer.clone(), CronOwnership::Foreign);
    let source = service_with(settings(2), placement.clone());
    source.register_normal::<EchoTask>().unwrap();
    let handle = source
        .schedule_cron(every_second(), EchoTask(vec![1]))
        .await
        .unwrap();

    let wire = placement.last_announced();
    for _ in 0..3 {
        peer.accept_cron_admit(wire.clone()).await.unwrap();
    }

    assert!(peer.lookup_cron::<EchoTask>(handle.id()).await.is_ok());
    peer.schedule_cron(every_second(), EchoTask(vec![2]))
        .await
        .expect("重复宣告不得占用第二个 schedule 槽位");
    source.shutdown().await.unwrap();
    peer.as_ref().shutdown().await.unwrap();
}

/// 对端未注册目标任务且本进程关闭调度时，集群内无任何进程可持有该计划，`schedule_cron` 直接返回 `NoScheduler`。
#[tokio::test]
async fn a_schedule_no_process_can_own_fails_closed() {
    let peer = Arc::new(TaskService::new(settings(2)).unwrap());
    let mut disabled = settings(2);
    disabled.scheduling_enabled = false;
    let source = service_with(
        disabled,
        PeerPlacement::new(peer.clone(), CronOwnership::Foreign),
    );
    source.register_normal::<EchoTask>().unwrap();

    for _ in 0..2 {
        let error = source
            .schedule_cron(every_second(), EchoTask(vec![1]))
            .await
            .expect_err("没有任何进程能拥有这条 schedule 时必须报错");
        assert!(
            matches!(error, CronScheduleError::NoScheduler),
            "实际 {error:?}"
        );
    }
    source.shutdown().await.unwrap();
    peer.as_ref().shutdown().await.unwrap();
}

/// 发布扇出被调用方中途丢弃后，同内容重试会补做跨进程宣告，无人接纳时仍返回 `NoScheduler`。
#[tokio::test]
async fn a_retry_after_an_abandoned_publish_still_fails_closed() {
    let mut disabled = settings(2);
    disabled.scheduling_enabled = false;
    disabled.control_timeout = Some(Duration::from_secs(5));
    let placement = StallFirstAnnounce::new();
    let source = service_with(disabled, placement.clone());
    source.register_normal::<EchoTask>().unwrap();

    let abandoned = tokio::time::timeout(
        Duration::from_millis(100),
        source.schedule_cron(every_second(), EchoTask(vec![1])),
    )
    .await;
    assert!(abandoned.is_err(), "第一次发布必须卡在扇出里被丢弃");
    let error = source
        .schedule_cron(every_second(), EchoTask(vec![1]))
        .await
        .expect_err("重试必须补做发布并 fail-closed");
    assert!(
        matches!(error, CronScheduleError::NoScheduler),
        "实际 {error:?}"
    );
    assert_eq!(placement.announced(), 2);
    source.shutdown().await.unwrap();
}

/// 本进程关闭调度而集群内存在其他调度成员时，`schedule_cron` 正常返回，本机跳过触发但持续推进游标。
#[tokio::test]
async fn scheduling_disabled_never_triggers_but_still_advances() {
    let peer = Arc::new(TaskService::new(settings(4)).unwrap());
    peer.register_normal::<EchoTask>().unwrap();
    let mut disabled = settings(4);
    disabled.scheduling_enabled = false;
    let source = service_with(
        disabled,
        PeerPlacement::new(peer.clone(), CronOwnership::Foreign),
    );
    source.register_normal::<EchoTask>().unwrap();
    let before = skipped_total(&source.render_metrics());

    let handle = source
        .schedule_cron(every_second(), EchoTask(vec![3]))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(1_200)).await;
    settle().await;

    assert!(
        handle
            .occurrences(CronOccurrenceCursor::Start, 32)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(skipped_total(&source.render_metrics()) > before);
    source.shutdown().await.unwrap();
    peer.as_ref().shutdown().await.unwrap();
}
