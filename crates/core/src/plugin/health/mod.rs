use crate::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use crate::sync::{Mutex, RwLock};
use std::sync::Arc;
use tokio::sync::watch;

use super::tasks::bounded_failure;

mod gate;
pub use gate::{HealthGate, HealthVerdict};

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActivationState {
    Staged,
    Services,
    Active,
    Closed,
}

/// 全图启动屏障的只读视图。能力 plugin 用它把业务准入钉在 manager 提交全图 Active 之后，而不是各自 `ready` hook 返回时：后者早于全图提交，启动失败会留下提前执行的副作用。
#[derive(Clone)]
pub struct PluginActivation {
    receiver: watch::Receiver<ActivationState>,
}

impl PluginActivation {
    /// 严格等于 `ActivationState::Active`：Staged 与 Services 都是 false，drain 期间保持 true，只有 shutdown 的 drain 结束后才转 Closed。
    pub fn is_active(&self) -> bool {
        *self.receiver.borrow() == ActivationState::Active
    }

    pub async fn is_activated(&self) -> bool {
        self.settled(|state| state == ActivationState::Active).await
    }

    pub(crate) async fn services_activated(&self) -> bool {
        self.settled(|state| matches!(state, ActivationState::Services | ActivationState::Active))
            .await
    }

    /// Closed 与 sender 丢弃都按未激活处理。
    async fn settled(&self, activated: impl Fn(ActivationState) -> bool) -> bool {
        let mut receiver = self.receiver.clone();
        let settled = receiver
            .wait_for(|state| activated(*state) || *state == ActivationState::Closed)
            .await
            .map(|state| activated(*state));
        settled.unwrap_or(false)
    }
}

#[derive(Default)]
struct AdmissionState {
    requested: bool,
    unready: usize,
}

#[derive(Default)]
struct AdmissionGate {
    accepting: AtomicBool,
    draining: AtomicBool,
    transition: Mutex<AdmissionState>,
    failed: watch::Sender<bool>,
}

impl AdmissionGate {
    fn is_draining(&self) -> bool {
        self.draining.load(Ordering::Acquire)
    }

    /// drain 开始后 accepting 只由 manager 在 drain 全部结束时关闭：它同时表达「本机仍是有效的放置与执行成员」，某个 hook 失败就关掉会让其余能力在收尾前失效；drain 中的失败只记入 health。调用方必须持有 `transition` 锁。
    fn close_unless_draining(&self) {
        if !self.is_draining() {
            self.accepting.store(false, Ordering::Release);
        }
    }
}

#[derive(Clone)]
pub struct PluginHealth {
    plugin: &'static str,
    ready: Arc<AtomicBool>,
    failure_count: Arc<AtomicU64>,
    failures: Arc<Mutex<Vec<String>>>,
    transient: Arc<Mutex<Option<String>>>,
    admission: Arc<AdmissionGate>,
}

impl PluginHealth {
    fn new(plugin: &'static str, admission: Arc<AdmissionGate>) -> Self {
        Self {
            plugin,
            ready: Arc::new(AtomicBool::new(false)),
            failure_count: Arc::new(AtomicU64::new(0)),
            failures: Arc::new(Mutex::new(Vec::new())),
            transient: Arc::new(Mutex::new(None)),
            admission,
        }
    }

    pub fn plugin(&self) -> &'static str {
        self.plugin
    }

    pub fn is_ready(&self) -> bool {
        self.ready.load(Ordering::Acquire) && self.failure_count.load(Ordering::Acquire) == 0
    }

    /// 能力面的准入判据，与 readiness 分开：`not_ready_soft` 只表达「暂时不该进 LB 轮转」，drain 窗口里每个 plugin 都会被打上它。能力准入只应被 `fail()` 的终局失败关闭，否则已接纳的工作会在收尾前就被判失效（DESIGN 19）。
    pub fn has_failed(&self) -> bool {
        self.failure_count.load(Ordering::Acquire) != 0
    }

    pub fn ready(&self) {
        // failure_count 必须在 transition 锁内读，否则并发 fail() 的终局失败会被 probe 恢复重新打开 admission
        let mut state = self.admission.transition.lock();
        if self.failure_count.load(Ordering::Acquire) != 0 {
            return;
        }
        if !self.ready.swap(true, Ordering::AcqRel) {
            state.unready = state.unready.saturating_sub(1);
        }
        *self.transient.lock() = None;
        if state.requested && state.unready == 0 && !self.admission.is_draining() {
            self.admission.accepting.store(true, Ordering::Release);
        }
    }

    pub fn not_ready(&self, reason: impl Into<String>) {
        let mut state = self.admission.transition.lock();
        if self.ready.swap(false, Ordering::AcqRel) {
            state.unready = state.unready.saturating_add(1);
        }
        *self.transient.lock() = Some(bounded_failure(reason.into()));
        self.admission.close_unless_draining();
    }

    /// 依赖探测抖动只应让本 plugin 的 readiness 转红。`accepting` 同时决定 Fabric 放置候选集与已建连接的存活，一次 DB 抖动关闭它等于把本机托管的全部实体冷迁移。
    pub fn not_ready_soft(&self, reason: impl Into<String>) {
        let mut state = self.admission.transition.lock();
        if self.ready.swap(false, Ordering::AcqRel) {
            state.unready = state.unready.saturating_add(1);
        }
        *self.transient.lock() = Some(bounded_failure(reason.into()));
    }

    pub fn set_ready(&self, ready: bool) {
        if ready {
            self.ready();
        } else {
            self.not_ready("plugin reported not ready");
        }
    }

    pub fn fail(&self, message: impl Into<String>) {
        let mut state = self.admission.transition.lock();
        if self.ready.swap(false, Ordering::AcqRel) {
            state.unready = state.unready.saturating_add(1);
        }
        self.admission.close_unless_draining();
        if !self.admission.is_draining() {
            self.admission.failed.send_replace(true);
        }
        let mut count = self.failure_count.load(Ordering::Acquire);
        while let Err(observed) = self.failure_count.compare_exchange_weak(
            count,
            count.saturating_add(1),
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            count = observed;
        }
        let mut failures = self.failures.lock();
        if failures.len() < super::tasks::PLUGIN_FAILURE_CAPACITY {
            failures.push(bounded_failure(message.into()));
        }
    }

    pub fn failures(&self) -> Vec<String> {
        self.failures.lock().clone()
    }

    pub fn transient_reason(&self) -> Option<String> {
        self.transient.lock().clone()
    }

    fn failure_count(&self) -> usize {
        usize::try_from(self.failure_count.load(Ordering::Acquire)).unwrap_or(usize::MAX)
    }
}

#[derive(Clone)]
pub struct PluginReadiness {
    admission: Arc<AdmissionGate>,
    plugins: Arc<RwLock<Vec<PluginHealth>>>,
    activation_tx: Arc<watch::Sender<ActivationState>>,
    activation: PluginActivation,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginStatus {
    pub plugin: &'static str,
    pub ready: bool,
    pub failure_count: usize,
    pub transient_reason: Option<String>,
}

impl PluginReadiness {
    pub fn is_ready(&self) -> bool {
        self.admission.accepting.load(Ordering::Acquire)
    }

    /// 每个 plugin 的动态 health 都为 ready。与 `is_ready` 分开：`not_ready_soft` 只让它转假，admission 与 Fabric 放置候选集保持打开，进程的 `/readyz` 两者都要求。
    pub fn is_every_plugin_ready(&self) -> bool {
        self.plugins.read().iter().all(PluginHealth::is_ready)
    }

    /// drain 窗口：本机停止接纳外部新工作，但仍是有效的放置与执行成员，已接纳的 Resident 调用、Event 与本机 Task 必须跑完。
    pub fn is_draining(&self) -> bool {
        self.admission.draining.load(Ordering::Acquire)
    }

    pub(super) fn health(&self, plugin: &'static str) -> PluginHealth {
        PluginHealth::new(plugin, self.admission.clone())
    }

    /// drain 之外任一 plugin 调用 `fail` 后完成。终局失败不可恢复，进程继续存活只会永久 503，进程入口据此停机并以错误退出，交给进程管理器重启。
    pub async fn terminal_failure(&self) {
        let mut failed = self.admission.failed.subscribe();
        let _ = failed.wait_for(|failed| *failed).await;
    }

    pub fn failures(&self) -> Vec<(&'static str, Vec<String>)> {
        self.plugins
            .read()
            .iter()
            .filter_map(|health| {
                let failures = health.failures();
                (!failures.is_empty()).then_some((health.plugin(), failures))
            })
            .collect()
    }

    pub fn statuses(&self) -> Vec<PluginStatus> {
        self.plugins
            .read()
            .iter()
            .map(|health| PluginStatus {
                plugin: health.plugin(),
                ready: health.is_ready(),
                failure_count: health.failure_count(),
                transient_reason: health.transient_reason(),
            })
            .collect()
    }

    pub(crate) fn install(&self, health: Vec<PluginHealth>) {
        let mut state = self.admission.transition.lock();
        state.unready = health.iter().filter(|item| !item.is_ready()).count();
        *self.plugins.write() = health;
    }

    pub(crate) fn activation(&self) -> PluginActivation {
        self.activation.clone()
    }

    pub(crate) fn activate_services(&self) {
        self.activation_tx.send_replace(ActivationState::Services);
    }

    /// 在 `transition` 锁内翻转，health 的状态转换据此判定是否仍可关闭或重开 accepting。
    pub(crate) fn set_draining(&self) {
        let _state = self.admission.transition.lock();
        self.admission.draining.store(true, Ordering::Release);
    }

    /// 被拒的开启请求不留下 `requested`：否则之后任一 health 恢复都会替从未激活的进程打开 accepting。
    pub(crate) fn set_accepting(&self, accepting: bool) -> bool {
        let mut state = self.admission.transition.lock();
        if accepting && state.unready == 0 {
            state.requested = true;
            self.activation_tx.send_replace(ActivationState::Active);
            self.admission.accepting.store(true, Ordering::Release);
            true
        } else if accepting {
            false
        } else {
            state.requested = false;
            self.admission.accepting.store(false, Ordering::Release);
            self.activation_tx.send_replace(ActivationState::Closed);
            true
        }
    }
}

impl Default for PluginReadiness {
    fn default() -> Self {
        let (activation_tx, receiver) = watch::channel(ActivationState::Staged);
        Self {
            admission: Arc::new(AdmissionGate::default()),
            plugins: Arc::new(RwLock::new(Vec::new())),
            activation_tx: Arc::new(activation_tx),
            activation: PluginActivation { receiver },
        }
    }
}

#[cfg(all(test, not(kxed_loom)))]
mod tests;

#[cfg(all(test, kxed_loom))]
mod loom_model;
