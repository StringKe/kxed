use super::{PluginError, PluginResult};
use parking_lot::RwLock;
use std::any::{type_name, Any, TypeId};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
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

    pub(crate) fn insert<T>(&self, owner: &'static str, value: T) -> PluginResult<Arc<T>>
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

#[cfg(test)]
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

    #[test]
    fn framework_state_constructor_keeps_state_open() {
        let state = AppState::with_framework_state(String::from("value")).unwrap();

        assert_eq!(state.require::<String>().unwrap().as_str(), "value");
    }
}
