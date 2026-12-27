use super::memory::{ConnectionLocality, connection_locality};
use sea_orm::DatabaseConnection;
use std::sync::Mutex;

#[derive(Debug)]
enum SuppliedLocalityState {
    Pending(DatabaseConnection),
    Resolved(ConnectionLocality),
}

#[derive(Debug)]
pub(crate) struct SuppliedDatabaseProcessLocal {
    state: Mutex<SuppliedLocalityState>,
}

impl SuppliedDatabaseProcessLocal {
    pub(crate) fn new(connection: DatabaseConnection) -> Self {
        Self {
            state: Mutex::new(SuppliedLocalityState::Pending(connection)),
        }
    }

    pub(crate) fn locality(&self) -> ConnectionLocality {
        let connection = {
            let guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            match &*guard {
                SuppliedLocalityState::Resolved(locality) => return locality.clone(),
                SuppliedLocalityState::Pending(connection) => connection.clone(),
            }
        };
        let locality = connection_locality(&connection);
        if !matches!(locality, ConnectionLocality::Indeterminate(_)) {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if matches!(*guard, SuppliedLocalityState::Pending(_)) {
                *guard = SuppliedLocalityState::Resolved(locality.clone());
            }
        }
        locality
    }
}

#[cfg(test)]
#[path = "supplied_tests.rs"]
mod supplied_tests;
