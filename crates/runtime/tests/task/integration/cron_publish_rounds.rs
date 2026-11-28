use crate::support;

use kxed_runtime::task::{
    CronCancelOutcome, CronOwnership, CronSchedule, CronScheduleError, TaskService, TaskSettings,
};
use std::sync::Arc;
use std::time::Duration;
use support::cron::scripted::RoundRobinPlacement;
use support::cron::{service_with, FixedPlacement, PeerPlacement};
use support::{settle, EchoTask};

fn settings() -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.cron_schedules = 4;
    settings.cron_occurrences = 8;
    settings.result_ttl = Duration::from_millis(1);
    settings.admission_timeout = Duration::from_millis(200);
    settings.control_timeout = Some(Duration::from_millis(200));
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
            .schedule_cron(hourly(), EchoTask(vec![1]))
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

/// 集群已在更高代次持有同内容计划时，发布方直接采纳该代次，不回退到初始代次。
#[tokio::test(start_paused = true)]
async fn publishing_adopts_a_higher_generation_the_cluster_already_holds() {
    let holder = peer();
    bump_to(&holder, 1).await;
    holder
        .schedule_cron(hourly(), EchoTask(vec![1]))
        .await
        .unwrap();

    let placement = PeerPlacement::new(holder.clone(), CronOwnership::Foreign);
    let creator = service_with(settings(), placement.clone());
    creator.register_normal::<EchoTask>().unwrap();
    let handle = creator
        .schedule_cron(hourly(), EchoTask(vec![1]))
        .await
        .expect("采纳集群代次之后必须发布成功");
    settle().await;

    assert_eq!(
        placement.announce_count(),
        1,
        "采纳分支一轮就该收敛，不该继续进位"
    );
    assert!(holder.lookup_cron::<EchoTask>(handle.id()).await.is_ok());

    creator.shutdown().await.unwrap();
    holder.as_ref().shutdown().await.unwrap();
}

/// 目标代次在集群中已有取消墓碑时，发布方递增到更高代次重发，越过墓碑在对端落地。
#[tokio::test(start_paused = true)]
async fn publishing_skips_past_a_generation_the_cluster_cancelled() {
    let holder = peer();
    bump_to(&holder, 1).await;

    let placement = PeerPlacement::new(holder.clone(), CronOwnership::Foreign);
    let creator = service_with(settings(), placement.clone());
    creator.register_normal::<EchoTask>().unwrap();
    let handle = creator
        .schedule_cron(hourly(), EchoTask(vec![1]))
        .await
        .expect("跳过被取消的代次之后必须发布成功");
    settle().await;

    assert_eq!(
        placement.announce_count(),
        2,
        "第一轮撞上 tombstone，第二轮才落地"
    );
    assert!(
        holder.lookup_cron::<EchoTask>(handle.id()).await.is_ok(),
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
        schedule_id: kxed_runtime::task::CronScheduleId,
        incarnation: u64,
    }
    let holder = peer();
    let id = holder
        .schedule_cron(hourly(), EchoTask(vec![1]))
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
        .schedule_cron(hourly(), EchoTask(vec![1]))
        .await
        .expect_err("最后一个代次已被取消时不能发布");
    assert_eq!(error, CronScheduleError::AdmissionTimeout);
    assert_eq!(placement.announce_count(), 1);
    assert!(creator.lookup_cron::<EchoTask>(id).await.is_err());

    creator.shutdown().await.unwrap();
    holder.as_ref().shutdown().await.unwrap();
}

/// 每轮发布都被更高代次的取消记录拦截时，进位在耗尽固定轮次预算后放弃并返回 `AdmissionTimeout`。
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
        .schedule_cron(hourly(), EchoTask(vec![1]))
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
