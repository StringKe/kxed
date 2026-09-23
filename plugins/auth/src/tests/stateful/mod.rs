mod lifecycle;
mod plugin;
#[cfg(feature = "session")]
mod session;
#[cfg(feature = "storage-sql")]
mod sql;
mod store;
mod token;

use crate::{AuthError, AuthFuture, AuthSessionValidator, StoredAuthSession};
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Default)]
struct AccountVersion(AtomicUsize);

impl AuthSessionValidator for AccountVersion {
    fn valid<'a>(&'a self, record: &'a StoredAuthSession) -> AuthFuture<'a, bool> {
        Box::pin(async move {
            let Some(stamp) = &record.principal.security_stamp else {
                return Err(AuthError::Unavailable);
            };
            Ok(*stamp == self.0.load(Ordering::SeqCst).to_string())
        })
    }
}
