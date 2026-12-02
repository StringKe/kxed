#[cfg(feature = "fly")]
mod proof;

#[cfg(feature = "fly")]
pub(super) use proof::{Keys, Origin};
#[cfg(feature = "fly")]
pub(crate) use proof::{MountRecovery, Signer};

pub(crate) const PAYLOAD_KEY: &str = "recovery_proof";
