use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum LifecyclePhase {
    Registering,
    Building,
    Built,
    Starting,
    Ready,
    Draining,
    Drained,
    Stopping,
    Stopped,
    Failed,
}

impl LifecyclePhase {
    pub const ALL: [Self; 10] = [
        Self::Registering,
        Self::Building,
        Self::Built,
        Self::Starting,
        Self::Ready,
        Self::Draining,
        Self::Drained,
        Self::Stopping,
        Self::Stopped,
        Self::Failed,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Registering => "registering",
            Self::Building => "building",
            Self::Built => "built",
            Self::Starting => "starting",
            Self::Ready => "ready",
            Self::Draining => "draining",
            Self::Drained => "drained",
            Self::Stopping => "stopping",
            Self::Stopped => "stopped",
            Self::Failed => "failed",
        }
    }

    fn from_u8(value: u8) -> Self {
        Self::ALL
            .get(value as usize)
            .copied()
            .unwrap_or(Self::Failed)
    }
}

#[derive(Clone)]
pub struct PluginLifecycle {
    phase: Arc<AtomicU8>,
}

impl Default for PluginLifecycle {
    fn default() -> Self {
        Self {
            phase: Arc::new(AtomicU8::new(LifecyclePhase::Registering as u8)),
        }
    }
}

impl PluginLifecycle {
    pub fn phase(&self) -> LifecyclePhase {
        LifecyclePhase::from_u8(self.phase.load(Ordering::Acquire))
    }

    pub(crate) fn set(&self, phase: LifecyclePhase) {
        self.phase.store(phase as u8, Ordering::Release);
    }
}
