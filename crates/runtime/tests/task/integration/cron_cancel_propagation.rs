use crate::support;

use kxed_runtime::task::{
    CronCancelOutcome, CronControlError, CronLookupError, CronOccurrenceCursor, CronOwnership,
    TaskService, TaskSettings,
};
use std::sync::Arc;
use std::time::Duration;
use support::cron::{
    accepted_total, cancel_total, every_minute, every_second, service_with, FixedPlacement,
    PeerPlacement,
};
use support::{settle, EchoTask};

/// 取消用例在暂停时钟下按秒推进，调大 `cron_resume_fence` 以隔离停摆探测，专注验证取消传播。
fn settings(schedules: usize) -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.cron_schedules = schedules;
    settings.cron_occurrences = 8;
    settings.result_ttl = Duration::from_secs(1);
    settings.admission_timeout = Duration::from_millis(200);
    settings.control_timeout = Some(Duration::from_millis(200));
    settings.cron_resume_fence = Duration::from_secs(600);
    settings
}

/// 取消请求传播至实际触发的远端持有者，避免创建方返回 `Ok` 后远端持有者继续触发。
#[tokio::test(start_paused = true)]
async fn cancel_on_the_creator_stops_the_foreign_owner() {
    let owner = Arc::new(TaskService::new(settings(4)).unwrap());
    owner.register_normal::<EchoTask>().unwrap();
    let placement = PeerPlacement::new(owner.clone(), CronOwnership::Foreign);
    let creator = service_with(settings(4), placement);
    creator.register_normal::<EchoTask>().unwrap();

    let handle = creator
        .schedule_cron(every_second(), EchoTask(vec![1]))
        .await
        .unwrap();
    let landed = owner
        .lookup_cron::<EchoTask>(handle.id())
        .await
        .expect("宣告过的 schedule 必须落在对端");
    tokio::time::advance(Duration::from_secs(1)).await;
    settle().await;
    assert!(
        !landed
            .occurrences(CronOccurrenceCursor::Start, 32)
            .await
            .unwrap()
            .is_empty(),
        "对端持有 record 才能作为 owner 触发"
    );

    assert_eq!(handle.cancel().await.unwrap(), CronCancelOutcome::Cancelled);
    assert_eq!(cancel_total(&creator.render_metrics(), "settled"), 1);

    let frozen = accepted_total(&owner.render_metrics());
    tokio::time::advance(Duration::from_secs(2)).await;
    settle().await;
    assert_eq!(
        accepted_total(&owner.render_metrics()),
        frozen,
        "取消之后 owner 不得再产出任何 occurrence"
    );
    assert_eq!(
        owner
            .lookup_cron::<EchoTask>(handle.id())
            .await
            .unwrap_err(),
        CronLookupError::NotFound,
        "occurrence 的 result TTL 过后，被取消的 record 必须从 owner 上消失"
    );

    creator.shutdown().await.unwrap();
    owner.as_ref().shutdown().await.unwrap();
}

/// 周期性重宣告命中对端的取消墓碑后就地收敛，防止仍持有先前记录的成员将已取消的计划送回。
#[tokio::test(start_paused = true)]
async fn a_re_announced_cancelled_incarnation_is_rejected_and_the_announcer_cancels() {
    let owner = Arc::new(TaskService::new(settings(1)).unwrap());
    owner.register_normal::<EchoTask>().unwrap();
    let placement = PeerPlacement::new(owner.clone(), CronOwnership::Foreign);
    let holder = service_with(settings(2), placement.clone());
    holder.register_normal::<EchoTask>().unwrap();

    let announced = holder
        .schedule_cron(every_minute(), EchoTask(vec![2]))
        .await
        .unwrap();
    let owned = owner
        .lookup_cron::<EchoTask>(announced.id())
        .await
        .expect("宣告过的 schedule 必须落在对端");
    assert_eq!(owned.cancel().await.unwrap(), CronCancelOutcome::Cancelled);

    // 逐秒推进直到重宣告周期触发：一次性跳 30 秒会落在周期边界上，是否越过边界取决于调度器启动时刻的虚拟时钟。
    let announced_before = placement.announce_count();
    for _ in 0..45 {
        if placement.announce_count() > announced_before {
            break;
        }
        tokio::time::advance(Duration::from_secs(1)).await;
        settle().await;
    }
    assert!(
        placement.announce_count() > announced_before,
        "本轮必须真的发生过一次重宣告"
    );

    assert_eq!(
        owner
            .lookup_cron::<EchoTask>(announced.id())
            .await
            .unwrap_err(),
        CronLookupError::NotFound,
        "重宣告不得让已取消的 schedule 在 owner 上复活"
    );
    assert_eq!(
        holder
            .lookup_cron::<EchoTask>(announced.id())
            .await
            .unwrap_err(),
        CronLookupError::NotFound,
        "宣告方收到取消应答后必须停掉自己那一份"
    );
    owner
        .schedule_cron(every_minute(), EchoTask(vec![3]))
        .await
        .expect("被拒绝的重宣告不得占用 owner 仅有的 schedule 槽位");

    holder.shutdown().await.unwrap();
    owner.as_ref().shutdown().await.unwrap();
}

/// 同内容重建复用同一个 id：新代次保持有效，低代次的取消帧与低代次句柄均不影响新代次。
#[tokio::test(start_paused = true)]
async fn rebuild_after_cancel_survives_the_stale_cancel_and_the_old_handle() {
    let owner = Arc::new(TaskService::new(settings(4)).unwrap());
    owner.register_normal::<EchoTask>().unwrap();
    let placement = PeerPlacement::new(owner.clone(), CronOwnership::Foreign);
    let creator = service_with(settings(4), placement.clone());
    creator.register_normal::<EchoTask>().unwrap();

    let old_handle = creator
        .schedule_cron(every_second(), EchoTask(vec![4]))
        .await
        .unwrap();
    assert_eq!(
        old_handle.cancel().await.unwrap(),
        CronCancelOutcome::Cancelled
    );
    let stale_cancel = placement.last_cancel();

    let rebuilt = creator
        .schedule_cron(every_second(), EchoTask(vec![4]))
        .await
        .unwrap();
    assert_eq!(rebuilt.id(), old_handle.id(), "内容相同必须复用同一个 id");
    let landed = owner
        .lookup_cron::<EchoTask>(rebuilt.id())
        .await
        .expect("重建后的 schedule 必须重新落在对端");

    owner
        .accept_cron_cancel(stale_cancel)
        .await
        .expect("低代次取消必须正常应答，而非视作协议错误");
    tokio::time::advance(Duration::from_secs(1)).await;
    settle().await;
    assert!(
        !landed
            .occurrences(CronOccurrenceCursor::Start, 32)
            .await
            .unwrap()
            .is_empty(),
        "重放的低代次取消不得停掉新代次"
    );

    let rounds_before = placement.cancel_count();
    assert_eq!(
        old_handle.cancel().await.unwrap(),
        CronCancelOutcome::AlreadyCancelled,
        "低代次句柄只能取消所属代次"
    );
    assert_eq!(
        placement.cancel_count(),
        rounds_before,
        "低代次句柄不得再发一轮取消去影响新代次"
    );
    assert!(owner.lookup_cron::<EchoTask>(rebuilt.id()).await.is_ok());
    assert!(creator.lookup_cron::<EchoTask>(rebuilt.id()).await.is_ok());

    creator.shutdown().await.unwrap();
    owner.as_ref().shutdown().await.unwrap();
}

/// 单轮扇出未收齐确认时返回 `Unavailable` 表示本机已停止而集群尚未确认，重试同一次取消可幂等收敛到 settle。
#[tokio::test(start_paused = true)]
async fn unreachable_member_leaves_the_cancel_unavailable_until_a_retry_settles() {
    let holder = Arc::new(service_with(
        settings(4),
        FixedPlacement::new(CronOwnership::Unavailable),
    ));
    holder.register_normal::<EchoTask>().unwrap();
    let placement = PeerPlacement::new(holder.clone(), CronOwnership::Owned);
    let creator = service_with(settings(4), placement.clone());
    creator.register_normal::<EchoTask>().unwrap();

    let handle = creator
        .schedule_cron(every_second(), EchoTask(vec![5]))
        .await
        .unwrap();
    assert!(holder.lookup_cron::<EchoTask>(handle.id()).await.is_ok());
    tokio::time::advance(Duration::from_secs(1)).await;
    settle().await;
    assert!(
        accepted_total(&creator.render_metrics()) > 0,
        "创建方是 owner，必须先真的触发过"
    );

    placement.set_reachable(false);
    assert_eq!(
        handle.cancel().await.unwrap_err(),
        CronControlError::Unavailable
    );
    assert_eq!(cancel_total(&creator.render_metrics(), "unavailable"), 1);
    let frozen = accepted_total(&creator.render_metrics());
    tokio::time::advance(Duration::from_secs(2)).await;
    settle().await;
    assert_eq!(
        accepted_total(&creator.render_metrics()),
        frozen,
        "本机必须先停下来，才谈得上等集群确认"
    );
    assert!(
        holder.lookup_cron::<EchoTask>(handle.id()).await.is_ok(),
        "这一轮根本没送到，对端不该有任何变化"
    );

    placement.set_reachable(true);
    assert_eq!(handle.cancel().await.unwrap(), CronCancelOutcome::Cancelled);
    assert_eq!(cancel_total(&creator.render_metrics(), "settled"), 1);
    assert_eq!(
        holder
            .lookup_cron::<EchoTask>(handle.id())
            .await
            .unwrap_err(),
        CronLookupError::NotFound
    );

    creator.shutdown().await.unwrap();
    holder.as_ref().shutdown().await.unwrap();
}

/// 发起方在扇出中途失去对端时取消停在 pending，由后台重试轮次继续收敛，防止计划在对端持续运行。
#[tokio::test(start_paused = true)]
async fn the_background_round_settles_a_cancel_the_caller_left_pending() {
    let holder = Arc::new(service_with(
        settings(4),
        FixedPlacement::new(CronOwnership::Unavailable),
    ));
    holder.register_normal::<EchoTask>().unwrap();
    let placement = PeerPlacement::new(holder.clone(), CronOwnership::Owned);
    let creator = service_with(settings(4), placement.clone());
    creator.register_normal::<EchoTask>().unwrap();

    let handle = creator
        .schedule_cron(every_minute(), EchoTask(vec![6]))
        .await
        .unwrap();
    settle().await;
    placement.set_reachable(false);
    assert_eq!(
        handle.cancel().await.unwrap_err(),
        CronControlError::Unavailable
    );
    assert!(holder.lookup_cron::<EchoTask>(handle.id()).await.is_ok());

    // 调用方停止介入后，由后台周期将 pending 取消推进到 settle。
    placement.set_reachable(true);
    let rounds = placement.cancel_count();
    for _ in 0..45 {
        if placement.cancel_count() > rounds {
            break;
        }
        tokio::time::advance(Duration::from_secs(1)).await;
        settle().await;
    }
    assert_eq!(
        cancel_total(&creator.render_metrics(), "retry_settled"),
        1,
        "后台重试轮次必须单独记账，否则 L1/L3 在监控上不可见"
    );
    assert_eq!(
        holder
            .lookup_cron::<EchoTask>(handle.id())
            .await
            .unwrap_err(),
        CronLookupError::NotFound,
        "重试收敛之后对端不得再持有这条 schedule"
    );

    creator.shutdown().await.unwrap();
    holder.as_ref().shutdown().await.unwrap();
}
