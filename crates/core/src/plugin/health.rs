use parking_lot::{Mutex, RwLock};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::watch;

use super::tasks::bounded_failure;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActivationState {
    Staged,
    Services,
    Active,
    Closed,
}

#[derive(Clone)]
pub struct PluginActivation {
    receiver: watch::Receiver<ActivationState>,
}

impl PluginActivation {
    pub fn is_active(&self) -> bool {
        *self.receiver.borrow() == ActivationState::Active
    }

    pub async fn activated(&self) -> bool {
        let mut receiver = self.receiver.clone();
        loop {
            match *receiver.borrow() {
                ActivationState::Active => return true,
                ActivationState::Closed => return false,
                ActivationState::Staged | ActivationState::Services => {}
            }
            if receiver.changed().await.is_err() {
                return false;
            }
        }
    }

    pub(crate) async fn services_activated(&self) -> bool {
        let mut receiver = self.receiver.clone();
        loop {
            match *receiver.borrow() {
                ActivationState::Services | ActivationState::Active => return true,
                ActivationState::Closed => return false,
                ActivationState::Staged => {}
            }
            if receiver.changed().await.is_err() {
                return false;
            }
        }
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
    transition: Mutex<AdmissionState>,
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
        if state.requested && state.unready == 0 {
            self.admission.accepting.store(true, Ordering::Release);
        }
    }

    pub fn not_ready(&self, reason: impl Into<String>) {
        let mut state = self.admission.transition.lock();
        if self.ready.swap(false, Ordering::AcqRel) {
            state.unready = state.unready.saturating_add(1);
        }
        *self.transient.lock() = Some(bounded_failure(reason.into()));
        self.admission.accepting.store(false, Ordering::Release);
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
        self.admission.accepting.store(false, Ordering::Release);
        let _ = self
            .failure_count
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                Some(count.saturating_add(1))
            });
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

    pub(super) fn health(&self, plugin: &'static str) -> PluginHealth {
        PluginHealth::new(plugin, self.admission.clone())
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

    pub(crate) fn set_accepting(&self, accepting: bool) -> bool {
        let mut state = self.admission.transition.lock();
        state.requested = accepting;
        if accepting && state.unready == 0 {
            self.activation_tx.send_replace(ActivationState::Active);
            self.admission.accepting.store(true, Ordering::Release);
            true
        } else if accepting {
            false
        } else {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transient_health_recovers_admission_but_terminal_failure_does_not() {
        let readiness = PluginReadiness::default();
        let health = readiness.health("database");
        readiness.install(vec![health.clone()]);

        health.ready();
        assert!(readiness.set_accepting(true));
        assert!(readiness.is_ready());

        health.not_ready("database unavailable");
        assert!(!readiness.is_ready());
        assert_eq!(
            health.transient_reason().as_deref(),
            Some("database unavailable")
        );

        health.ready();
        assert!(readiness.is_ready());
        assert_eq!(health.transient_reason(), None);

        health.fail("probe task exited");
        health.ready();
        assert!(!readiness.is_ready());
        assert_eq!(health.failures(), vec!["probe task exited"]);
    }

    #[test]
    fn concurrent_probe_recovery_never_reopens_admission_after_a_terminal_failure() {
        for _ in 0..512 {
            let readiness = PluginReadiness::default();
            let health = readiness.health("database");
            readiness.install(vec![health.clone()]);
            health.ready();
            assert!(readiness.set_accepting(true));
            health.not_ready("probe unavailable");

            let barrier = Arc::new(std::sync::Barrier::new(2));
            std::thread::scope(|scope| {
                let start = barrier.clone();
                let recovering = health.clone();
                scope.spawn(move || {
                    start.wait();
                    recovering.ready();
                });
                let start = barrier.clone();
                let failing = health.clone();
                scope.spawn(move || {
                    start.wait();
                    failing.fail("worker task exited");
                });
            });

            assert!(!health.is_ready());
            assert!(!readiness.is_ready());
        }
    }
}
