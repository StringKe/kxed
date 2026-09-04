mod support;

use bytes::Bytes;
use kxed_task::{
    CronAnnounceFuture, CronHandoffError, CronHandoffFuture, CronOccurrenceCursor, CronOwnership,
    CronPlacement, CronSchedule, CronScheduleError, InstalledTaskAdapter, TaskService,
    TaskSettings,
};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use support::{options, settle, EchoTask};

fn skipped_total(metrics: &str) -> u64 {
    let needle = "kxed_task_cron_occurrence_total{outcome=\"skipped\"} ";
    metrics
        .lines()
        .find_map(|line| line.strip_prefix(needle))
        .unwrap_or_else(|| panic!("missing `{needle}` line in metrics output:\n{metrics}"))
        .trim()
        .parse()
        .unwrap_or_else(|_| panic!("non-numeric value for `{needle}`"))
}

fn settings(schedules: usize) -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.cron_schedules = schedules;
    settings.cron_occurrences = 8;
    settings.admission_deadline = Duration::from_millis(200);
    settings.control_deadline = Duration::from_millis(200);
    settings
}

fn every_second() -> CronSchedule {
    CronSchedule::parse("* * * * * * *").unwrap()
}

/// 把 `announce_schedule` 直接转发给另一个进程的 `accept_cron_admit`：
/// 编解码、声明校验与容量判定全部走真实路径，只把 Fabric 的跨进程路由
/// 换成同一测试进程内的直接调用。
struct PeerPlacement {
    peer: Arc<TaskService>,
    ownership: CronOwnership,
    announced: Mutex<Vec<Bytes>>,
}

impl PeerPlacement {
    fn new(peer: Arc<TaskService>, ownership: CronOwnership) -> Arc<Self> {
        Arc::new(Self {
            peer,
            ownership,
            announced: Mutex::new(Vec::new()),
        })
    }

    fn last_announced(&self) -> Bytes {
        self.announced
            .lock()
            .unwrap()
            .last()
            .cloned()
            .expect("schedule_cron must announce the template exactly once")
    }
}

impl CronPlacement for PeerPlacement {
    fn ownership(&self, _schedule: &[u8; 16]) -> CronOwnership {
        self.ownership
    }

    fn send_seen_handoff(
        &self,
        _schedule: &[u8; 16],
        _payload: Bytes,
        _deadline: Duration,
    ) -> CronHandoffFuture {
        Box::pin(async { Err(CronHandoffError::Unreachable) })
    }

    fn announce_schedule(&self, payload: Bytes, _deadline: Duration) -> CronAnnounceFuture {
        self.announced.lock().unwrap().push(payload.clone());
        let peer = self.peer.clone();
        Box::pin(async move {
            match peer.accept_cron_admit(payload).await {
                Ok(reply) => vec![reply],
                Err(_) => Vec::new(),
            }
        })
    }
}

fn service_with(settings: TaskSettings, placement: Arc<dyn CronPlacement>) -> TaskService {
    TaskService::with_adapter_and_placement(
        settings,
        InstalledTaskAdapter::local().inner(),
        placement,
    )
    .unwrap()
}

/// `schedule_cron` 返回之前模板必须已经落在每个 scheduling 成员上，否则 HRW
/// 把 owner 判给一个根本没有这条 record 的进程，schedule 静默永不触发。
#[tokio::test]
async fn a_new_schedule_lands_on_the_peer_and_fires_there() {
    let peer = Arc::new(TaskService::new(settings(4)).unwrap());
    peer.register_normal::<EchoTask>().unwrap();
    let placement = PeerPlacement::new(peer.clone(), CronOwnership::Foreign);
    let source = service_with(settings(4), placement);
    source.register_normal::<EchoTask>().unwrap();

    let handle = source
        .schedule_cron(EchoTask(vec![1]), every_second(), options(128))
        .await
        .unwrap();
    let landed = peer
        .lookup_schedule::<EchoTask>(handle.id())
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
    assert!(handle
        .occurrences(CronOccurrenceCursor::Start, 32)
        .await
        .unwrap()
        .is_empty());
    source.shutdown().await.unwrap();
    peer.as_ref().shutdown().await.unwrap();
}

/// 重复宣告按内容派生 id 幂等落地：不新建第二条 record，也不吃掉第二个
/// schedule 槽位，否则周期性重宣告会在几轮之内把对端容量耗尽。
#[tokio::test]
async fn re_announcing_the_same_template_consumes_no_extra_capacity() {
    let peer = Arc::new(TaskService::new(settings(2)).unwrap());
    peer.register_normal::<EchoTask>().unwrap();
    let placement = PeerPlacement::new(peer.clone(), CronOwnership::Foreign);
    let source = service_with(settings(2), placement.clone());
    source.register_normal::<EchoTask>().unwrap();
    let handle = source
        .schedule_cron(EchoTask(vec![1]), every_second(), options(128))
        .await
        .unwrap();

    let wire = placement.last_announced();
    for _ in 0..3 {
        peer.accept_cron_admit(wire.clone()).await.unwrap();
    }

    assert!(peer.lookup_schedule::<EchoTask>(handle.id()).is_ok());
    peer.schedule_cron(EchoTask(vec![2]), every_second(), options(128))
        .await
        .expect("重复宣告不得占用第二个 schedule 槽位");
    source.shutdown().await.unwrap();
    peer.as_ref().shutdown().await.unwrap();
}

/// 声明不匹配（对端没注册这个 kind）时对端必须拒绝落地：本进程又不参与调度，
/// 集群里没有任何进程能拥有这条 schedule，`schedule_cron` 必须 fail-closed，
/// 而不是返回一个永不触发的 handle。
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
            .schedule_cron(EchoTask(vec![1]), every_second(), options(128))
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

/// `scheduling_enabled = false` 且集群里确实有别的调度成员：本进程只是不参与
/// 触发，`schedule_cron` 正常返回，本地 cursor 仍然前进，重新启用时不会背上
/// 无界积压。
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
        .schedule_cron(EchoTask(vec![3]), every_second(), options(128))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(1_200)).await;
    settle().await;

    assert!(handle
        .occurrences(CronOccurrenceCursor::Start, 32)
        .await
        .unwrap()
        .is_empty());
    assert!(skipped_total(&source.render_metrics()) > before);
    source.shutdown().await.unwrap();
    peer.as_ref().shutdown().await.unwrap();
}
