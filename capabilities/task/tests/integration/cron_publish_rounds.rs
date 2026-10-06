use crate::support;

use kxed_task::{
    CronCancelOutcome, CronOwnership, CronSchedule, CronScheduleError, TaskService, TaskSettings,
};
use std::sync::Arc;
use std::time::Duration;
use support::cron::scripted::RoundRobinPlacement;
use support::cron::{service_with, FixedPlacement, PeerPlacement};
use support::{options, settle, EchoTask};

fn settings() -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.cron_schedules = 4;
    settings.cron_occurrences = 8;
    settings.result_ttl = Duration::from_millis(1);
    settings.admission_deadline = Duration::from_millis(200);
    settings.control_deadline = Some(Duration::from_millis(200));
    settings.cron_resume_fence = Duration::from_secs(600);
    settings
}

fn hourly() -> CronSchedule {
    CronSchedule::parse("0 0 * * * * *").unwrap()
}

/// 用取消加重建把一个进程推到指定代次：内容不变，`CronScheduleId` 也不变。
async fn bump_to(service: &TaskService, generations: u64) {
    for _ in 0..generations {
        let handle = service
            .schedule_cron(EchoTask(vec![1]), hourly(), options(128))
            .await
            .unwrap();
        assert_eq!(handle.cancel().await.unwrap(), CronCancelOutcome::Cancelled);
    }
}

fn peer() -> Arc<TaskService> {
    let service = Arc::new(service_with(
        settings(),
        FixedPlacement::new(CronOwnership::Unavailable),
    ));
    service.register_normal::<EchoTask>().unwrap();
    service
}

/// 集群已经在更高代次上持有同一份内容：新建方必须采纳那一代，而不是把集群
/// 拉回自己刚算出来的第 0 代。
#[tokio::test(start_paused = true)]
async fn publishing_adopts_a_higher_generation_the_cluster_already_holds() {
    let holder = peer();
    bump_to(&holder, 1).await;
    holder
        .schedule_cron(EchoTask(vec![1]), hourly(), options(128))
        .await
        .unwrap();

    let placement = PeerPlacement::new(holder.clone(), CronOwnership::Foreign);
    let creator = service_with(settings(), placement.clone());
    creator.register_normal::<EchoTask>().unwrap();
    let handle = creator
        .schedule_cron(EchoTask(vec![1]), hourly(), options(128))
        .await
        .expect("采纳集群代次之后必须发布成功");
    settle().await;

    assert_eq!(
        placement.announce_count(),
        1,
        "采纳分支一轮就该收敛，不该继续进位"
    );
    assert!(holder
        .lookup_schedule::<EchoTask>(handle.id())
        .await
        .is_ok());

    creator.shutdown().await.unwrap();
    holder.as_ref().shutdown().await.unwrap();
}

/// 集群刚取消过这一代：新建必须跳到取消之后的代次重发，否则对端的 tombstone
/// 会一直把它挡在门外，`schedule_cron` 交出的是一个永不触发的 handle。
#[tokio::test(start_paused = true)]
async fn publishing_skips_past_a_generation_the_cluster_cancelled() {
    let holder = peer();
    bump_to(&holder, 1).await;

    let placement = PeerPlacement::new(holder.clone(), CronOwnership::Foreign);
    let creator = service_with(settings(), placement.clone());
    creator.register_normal::<EchoTask>().unwrap();
    let handle = creator
        .schedule_cron(EchoTask(vec![1]), hourly(), options(128))
        .await
        .expect("跳过被取消的代次之后必须发布成功");
    settle().await;

    assert_eq!(
        placement.announce_count(),
        2,
        "第一轮撞上 tombstone，第二轮才落地"
    );
    assert!(
        holder
            .lookup_schedule::<EchoTask>(handle.id())
            .await
            .is_ok(),
        "跳到取消之后的代次必须真的落在对端"
    );

    creator.shutdown().await.unwrap();
    holder.as_ref().shutdown().await.unwrap();
}

/// 对端的取消代次已到 u64 上限时没有可跳到的新代次：发布必须在一轮内放弃，不能溢出。
#[tokio::test(start_paused = true)]
async fn publishing_gives_up_when_the_cluster_cancelled_the_last_generation() {
    #[derive(serde::Serialize)]
    struct CancelFrame {
        schedule_id: kxed_task::CronScheduleId,
        incarnation: u64,
    }
    let holder = peer();
    let id = holder
        .schedule_cron(EchoTask(vec![1]), hourly(), options(128))
        .await
        .unwrap()
        .id();
    let frame = postcard::to_allocvec(&CancelFrame {
        schedule_id: id,
        incarnation: u64::MAX,
    })
    .unwrap();
    holder.accept_cron_cancel(frame.into()).await.unwrap();

    let placement = PeerPlacement::new(holder.clone(), CronOwnership::Foreign);
    let creator = service_with(settings(), placement.clone());
    creator.register_normal::<EchoTask>().unwrap();
    let error = creator
        .schedule_cron(EchoTask(vec![1]), hourly(), options(128))
        .await
        .expect_err("最后一个代次已被取消时不能发布");
    assert_eq!(error, CronScheduleError::AdmissionTimeout);
    assert_eq!(placement.announce_count(), 1);
    assert!(creator.lookup_schedule::<EchoTask>(id).await.is_err());

    creator.shutdown().await.unwrap();
    holder.as_ref().shutdown().await.unwrap();
}

/// 每一轮都撞上一条更高代次的取消记录时，进位必须在有限轮数内放弃。没有上限
/// 的话 `schedule_cron` 会在一个持续变化的集群面前无限重发，永不返回。
#[tokio::test(start_paused = true)]
async fn publishing_gives_up_after_the_round_budget_is_spent() {
    let mut peers = Vec::new();
    for generation in 0..3 {
        let service = peer();
        bump_to(&service, generation + 1).await;
        peers.push(service);
    }
    let placement = RoundRobinPlacement::new(peers.clone());
    let creator = service_with(settings(), placement.clone());
    creator.register_normal::<EchoTask>().unwrap();

    let error = creator
        .schedule_cron(EchoTask(vec![1]), hourly(), options(128))
        .await
        .expect_err("每一轮都被更高代次的取消挡住时必须放弃");
    assert_eq!(error, CronScheduleError::AdmissionTimeout);
    assert_eq!(placement.rounds(), 3, "轮次预算必须真的用满且不超支");
    settle().await;

    creator.shutdown().await.unwrap();
    for service in peers {
        service.as_ref().shutdown().await.unwrap();
    }
}
