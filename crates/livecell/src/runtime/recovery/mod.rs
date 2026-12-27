mod proof;
#[cfg(test)]
mod tests;

pub(super) use proof::Keys;
#[cfg(feature = "fly")]
pub(super) use proof::Origin;
#[cfg(feature = "fly")]
pub(crate) use proof::{MountRecovery, Signer};

pub(crate) const PAYLOAD_KEY: &str = "recovery_proof";
