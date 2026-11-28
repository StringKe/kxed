use super::{PluginError, PluginResult};
use crate::sync::atomic::{AtomicBool, Ordering};
use crate::sync::RwLock;
use std::any::{type_name, Any, TypeId};
use std::collections::HashMap;
use std::sync::Arc;

type StateValue = Arc<dyn Any + Send + Sync>;

struct StateEntry {
    owner: &'static str,
    value: StateValue,
}

#[derive(Clone, Default)]
pub struct AppState {
    inner: Arc<RwLock<HashMap<TypeId, StateEntry>>>,
    closed: Arc<AtomicBool>,
}

impl AppState {
    #[doc(hidden)]
    pub fn with_framework_state<T>(value: T) -> PluginResult<Self>
    where
        T: Send + Sync + 'static,
    {
        let state = Self::default();
        state.insert("kxed", value)?;
        Ok(state)
    }

    pub fn get<T>(&self) -> Option<Arc<T>>
    where
        T: Send + Sync + 'static,
    {
        let value = self.inner.read().get(&TypeId::of::<T>())?.value.clone();
        value.downcast::<T>().ok()
    }

    pub fn require<T>(&self) -> PluginResult<Arc<T>>
    where
        T: Send + Sync + 'static,
    {
        self.get::<T>().ok_or(PluginError::MissingState {
            state: type_name::<T>(),
        })
    }

    pub fn contains<T>(&self) -> bool
    where
        T: Send + Sync + 'static,
    {
        self.inner.read().contains_key(&TypeId::of::<T>())
    }

    #[doc(hidden)]
    pub fn insert<T>(&self, owner: &'static str, value: T) -> PluginResult<Arc<T>>
    where
        T: Send + Sync + 'static,
    {
        if self.closed.load(Ordering::Acquire) {
            return Err(PluginError::StateClosed {
                state: type_name::<T>(),
            });
        }
        let mut states = self.inner.write();
        if self.closed.load(Ordering::Acquire) {
            return Err(PluginError::StateClosed {
                state: type_name::<T>(),
            });
        }
        let id = TypeId::of::<T>();
        if let Some(previous) = states.get(&id) {
            return Err(PluginError::DuplicateState {
                state: type_name::<T>(),
                first: previous.owner,
                second: owner,
            });
        }
        let value = Arc::new(value);
        states.insert(
            id,
            StateEntry {
                owner,
                value: value.clone(),
            },
        );
        Ok(value)
    }

    pub(crate) fn clear(&self) {
        self.closed.store(true, Ordering::Release);
        let states = std::mem::take(&mut *self.inner.write());
        drop(states);
    }
}

#[cfg(all(test, not(kxed_loom)))]
mod tests {
    use super::*;

    #[test]
    fn typed_state_is_shared_and_duplicate_owners_are_rejected() {
        let state = AppState::default();
        let inserted = state.insert("one", String::from("value")).unwrap();
        assert_eq!(inserted.as_str(), "value");
        assert_eq!(state.require::<String>().unwrap().as_str(), "value");
        assert!(matches!(
            state.insert("two", String::new()),
            Err(PluginError::DuplicateState {
                first: "one",
                second: "two",
                ..
            })
        ));
    }
}

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::*;
    use loom::thread;

    /// clear 与并发 insert：clear 返回后 map 一定为空，之后的 insert 一律被拒。
    #[test]
    fn a_concurrent_insert_never_survives_clear() {
        loom::model(|| {
            let state = AppState::default();
            let inserter = {
                let state = state.clone();
                thread::spawn(move || state.insert("plugin", String::from("value")).is_ok())
            };
            let clearer = {
                let state = state.clone();
                thread::spawn(move || state.clear())
            };
            let inserted = inserter.join().unwrap();
            clearer.join().unwrap();

            assert!(!state.contains::<String>());
            assert!(matches!(
                state.insert("late", String::from("late")),
                Err(PluginError::StateClosed { .. })
            ));
            if inserted {
                assert!(state.get::<String>().is_none());
            }
        });
    }
}
