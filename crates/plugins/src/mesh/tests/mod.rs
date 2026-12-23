mod config_and_errors;
mod frame_limit;
mod hello_and_e2e;
mod invariants;
mod mutual_dialing;
mod peer_acl;
mod property;
#[cfg(all(feature = "mesh", feature = "security"))]
mod security_interop;
mod wan;
mod worker_role;

const PSK_PRIMARY: &str = "0123456789abcdef0123456789abcdef";
const PSK_PREVIOUS: &str = "fedcba9876543210fedcba9876543210";
const PSK_WRONG: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
