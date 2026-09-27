use crate::support;

use kxed_task::{CronCancelOutcome, CronLookupError, CronOwnership, TaskService, TaskSettings};
use std::sync::Arc;
use std::time::Duration;
use support::cron::{
    accepted_total, every_second, fence_total, service_with, FixedPlacement, PeerPlacement,
};
use support::{options, settle, EchoTask};

fn settings() -> TaskSettings {
    sized_settings(4, 32)
}

fn sized_settings(schedules: usize, transfer_limit: usize) -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.cron_transfer_limit = transfer_limit;
    settings.cron_schedules = schedules;
    settings.cron_occurrences = 16;
    settings.result_ttl = Duration::from_secs(30);
    settings.admission_deadline = Duration::from_millis(200);
    settings.control_deadline = Duration::from_millis(200);
    settings.cron_resume_fence = Duration::from_secs(3);
    settings
}

/// 被挂起过的进程对集群的认知已经过期：恢复后直接按老 record 触发，跑的可能
/// 是别人早就取消掉的计划。必须先向对端重新确认，再决定要不要触发。
#[tokio::test(start_paused = true)]
async fn a_stalled_owner_revalidates_before_firing_after_resume() {
    let holder = Arc::new(service_with(
        settings(),
        FixedPlacement::new(CronOwnership::Unavailable),
    ));
    holder.register_normal::<EchoTask>().unwrap();
    let placement = PeerPlacement::new(holder.clone(), CronOwnership::Owned);
    let stalled = service_with(settings(), placement);
    stalled.register_normal::<EchoTask>().unwrap();

    let handle = stalled
        .schedule_cron(EchoTask(vec![1]), every_second(), options(128))
        .await
        .unwrap();
    // 先正常跑两拍：心跳武装之后，下一次超长间隔才算得上一次真的停摆。
    settle().await;
    for _ in 0..2 {
        tokio::time::advance(Duration::from_secs(1)).await;
        settle().await;
    }
    assert!(accepted_total(&stalled.render_metrics()) > 0);

    let landed = holder
        .lookup_schedule::<EchoTask>(handle.id())
        .await
        .expect("宣告过的 schedule 必须落在对端");
    assert_eq!(landed.cancel().await.unwrap(), CronCancelOutcome::Cancelled);

    let frozen = accepted_total(&stalled.render_metrics());
    tokio::time::advance(Duration::from_secs(10)).await;
    settle().await;

    assert_eq!(
        fence_total(&stalled.render_metrics(), "cancelled"),
        1,
        "停摆恢复后必须先确认，且确认结果是「这一代已经被取消」"
    );
    tokio::time::advance(Duration::from_secs(2)).await;
    settle().await;
    assert_eq!(
        accepted_total(&stalled.render_metrics()),
        frozen,
        "确认到取消之后不得补跑积压的 occurrence"
    );
    // 结果 TTL 归还最后一个 occurrence 之后，被取消的 record 才彻底离开本机。
    tokio::time::advance(Duration::from_secs(60)).await;
    settle().await;
    assert_eq!(
        stalled
            .lookup_schedule::<EchoTask>(handle.id())
            .await
            .unwrap_err(),
        CronLookupError::NotFound
    );

    stalled.shutdown().await.unwrap();
    holder.as_ref().shutdown().await.unwrap();
}

/// `N=1` 与「集群里只剩本机有调度资格」都没有可问的对端：此时本机就是最终
/// 权威，确认自己即可，绝不能因为问不到人就把自己的 schedule 停掉。
#[tokio::test(start_paused = true)]
async fn a_sole_member_confirms_its_suspects_without_peers() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let handle = service
        .schedule_cron(EchoTask(vec![2]), every_second(), options(128))
        .await
        .unwrap();
    settle().await;
    for _ in 0..2 {
        tokio::time::advance(Duration::from_secs(1)).await;
        settle().await;
    }
    let before = accepted_total(&service.render_metrics());
    assert!(before > 0);

    tokio::time::advance(Duration::from_secs(10)).await;
    settle().await;

    assert!(
        fence_total(&service.render_metrics(), "confirmed") >= 1,
        "没有对端时停摆恢复必须落在 confirmed，而不是 dropped"
    );
    assert!(service
        .lookup_schedule::<EchoTask>(handle.id())
        .await
        .is_ok());
    tokio::time::advance(Duration::from_secs(1)).await;
    settle().await;
    assert!(
        accepted_total(&service.render_metrics()) > before,
        "确认过之后 schedule 必须继续触发"
    );

    service.shutdown().await.unwrap();
}

/// 心跳武装两拍，再跳过 fence 阈值：这是所有停摆用例共用的复现步骤。
async fn stall(seconds: u64) {
    settle().await;
    for _ in 0..2 {
        tokio::time::advance(Duration::from_secs(1)).await;
        settle().await;
    }
    tokio::time::advance(Duration::from_secs(seconds)).await;
    settle().await;
}

/// 集群已经把这条 schedule 推到了下一代：本机手上的旧代次不能继续按自己的
/// seen window 与 revision 触发，必须换成集群那一代。
#[tokio::test(start_paused = true)]
async fn a_stalled_owner_adopts_the_generation_the_cluster_moved_to() {
    let holder = Arc::new(service_with(
        settings(),
        FixedPlacement::new(CronOwnership::Unavailable),
    ));
    holder.register_normal::<EchoTask>().unwrap();
    let placement = PeerPlacement::new(holder.clone(), CronOwnership::Owned);
    let stalled = service_with(settings(), placement);
    stalled.register_normal::<EchoTask>().unwrap();

    let handle = stalled
        .schedule_cron(EchoTask(vec![7]), every_second(), options(128))
        .await
        .unwrap();
    // 对端按同样内容取消后重建：id 不变，代次前进一代。
    let landed = holder
        .lookup_schedule::<EchoTask>(handle.id())
        .await
        .expect("宣告过的 schedule 必须落在对端");
    assert_eq!(landed.cancel().await.unwrap(), CronCancelOutcome::Cancelled);
    holder
        .schedule_cron(EchoTask(vec![7]), every_second(), options(128))
        .await
        .unwrap();

    stall(10).await;
    assert_eq!(
        fence_total(&stalled.render_metrics(), "adopted"),
        1,
        "对端持有更高代次时必须采纳，而不是确认自己那一代"
    );
    let before = accepted_total(&stalled.render_metrics());
    tokio::time::advance(Duration::from_secs(2)).await;
    settle().await;
    assert!(
        accepted_total(&stalled.render_metrics()) > before,
        "采纳新代次之后必须继续触发"
    );

    stalled.shutdown().await.unwrap();
    holder.as_ref().shutdown().await.unwrap();
}

/// 每个还活着的对端都说「我没有这条 schedule」：本机手上这份已经没有集群依据，
/// 就地停掉，但不写 tombstone——没人确认过它被取消。
#[tokio::test(start_paused = true)]
async fn a_stalled_owner_drops_a_schedule_no_peer_knows() {
    let peer = Arc::new(service_with(
        settings(),
        FixedPlacement::new(CronOwnership::Unavailable),
    ));
    peer.register_normal::<EchoTask>().unwrap();
    // 注册时还没有对端，模板因此只存在于本机。
    let placement = PeerPlacement::detached(CronOwnership::Owned);
    let stalled = service_with(settings(), placement.clone());
    stalled.register_normal::<EchoTask>().unwrap();
    stalled
        .schedule_cron(EchoTask(vec![8]), every_second(), options(128))
        .await
        .unwrap();
    placement.attach(peer.clone());

    stall(10).await;
    assert_eq!(fence_total(&stalled.render_metrics(), "dropped"), 1);
    let frozen = accepted_total(&stalled.render_metrics());
    tokio::time::advance(Duration::from_secs(2)).await;
    settle().await;
    assert_eq!(
        accepted_total(&stalled.render_metrics()),
        frozen,
        "被 drop 的 schedule 不得继续触发"
    );
    assert!(
        peer.accept_cron_admit(placement.last_announced())
            .await
            .is_ok(),
        "drop 不是取消决定，不得在对端留下挡住重宣告的 tombstone"
    );

    stalled.shutdown().await.unwrap();
    peer.as_ref().shutdown().await.unwrap();
}

/// 问不到人不是结论。对端失联时保持 suspect 不触发，等下一拍心跳重试；否则被
/// 网络隔离的进程会自己确认自己，然后照常触发别人早就取消的计划。
#[tokio::test(start_paused = true)]
async fn an_unreachable_peer_leaves_the_fence_unresolved_until_it_answers() {
    let holder = Arc::new(service_with(
        settings(),
        FixedPlacement::new(CronOwnership::Unavailable),
    ));
    holder.register_normal::<EchoTask>().unwrap();
    let placement = PeerPlacement::new(holder.clone(), CronOwnership::Owned);
    let stalled = service_with(settings(), placement.clone());
    stalled.register_normal::<EchoTask>().unwrap();
    stalled
        .schedule_cron(EchoTask(vec![9]), every_second(), options(128))
        .await
        .unwrap();

    placement.set_reachable(false);
    stall(10).await;
    let frozen = accepted_total(&stalled.render_metrics());
    assert!(fence_total(&stalled.render_metrics(), "unresolved") >= 1);
    assert_eq!(fence_total(&stalled.render_metrics(), "confirmed"), 0);
    tokio::time::advance(Duration::from_secs(2)).await;
    settle().await;
    assert_eq!(
        accepted_total(&stalled.render_metrics()),
        frozen,
        "没问出结论之前不得触发"
    );

    placement.set_reachable(true);
    for _ in 0..5 {
        tokio::time::advance(Duration::from_secs(1)).await;
        settle().await;
    }
    assert!(
        fence_total(&stalled.render_metrics(), "confirmed") >= 1,
        "对端恢复之后心跳必须把 suspect 推到确定结论"
    );
    assert!(
        accepted_total(&stalled.render_metrics()) > frozen,
        "确认之后必须恢复触发"
    );

    stalled.shutdown().await.unwrap();
    holder.as_ref().shutdown().await.unwrap();
}

/// 一批确认只处理 `cron_transfer_limit` 条，而 `cron_schedules` 可以是它的
/// 几十倍。只在检测到停摆的那一拍推一批的话，超出首批的 record 会永久停在
/// suspect：既不触发，也永远拿不到结论。
#[tokio::test(start_paused = true)]
async fn every_suspect_is_revalidated_even_beyond_one_batch() {
    let mut settings = sized_settings(5, 2);
    // 5 条 schedule 同时恢复触发：occurrence 预算要够，否则断言测的是容量。
    settings.cron_occurrences = 128;
    settings.result_ttl = Duration::from_millis(1);
    let service = service_with(settings, FixedPlacement::new(CronOwnership::Owned));
    service.register_normal::<EchoTask>().unwrap();
    for seed in 0..5u8 {
        service
            .schedule_cron(EchoTask(vec![seed]), every_second(), options(128))
            .await
            .unwrap();
    }

    stall(10).await;
    // 5 条 schedule、每批 2 条：至少还要两拍心跳才能全部收敛。
    for _ in 0..4 {
        tokio::time::advance(Duration::from_secs(1)).await;
        settle().await;
    }
    assert_eq!(
        fence_total(&service.render_metrics(), "confirmed"),
        5,
        "超出首批的 suspect 必须由后续心跳继续推进"
    );
    let before = accepted_total(&service.render_metrics());
    tokio::time::advance(Duration::from_secs(2)).await;
    settle().await;
    assert!(
        accepted_total(&service.render_metrics()) >= before + 5,
        "全部确认之后每条 schedule 都要恢复触发"
    );

    service.shutdown().await.unwrap();
}
