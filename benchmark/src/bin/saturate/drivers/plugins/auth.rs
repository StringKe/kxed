use super::repository;
use crate::run::{saturate, LoadFuture, Outcome, Overflow, Plan, Report};
use kxed::config::SecretString;
use kxed::plugin::PluginManager;
use kxed::plugins::auth::argon2::{Algorithm, Argon2, Params, PasswordHasher as _, Version};
use kxed::plugins::auth::{AuthPlugin, PasswordVerifier, PasswordVerifyError};
use kxed::serde_json::json;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

const PASSWORD: &str = "saturated password";
const CONCURRENCY: usize = 32;
/// 32 路并发乘以每路 16MiB 恰好等于 512MiB 的合计内存预算。
const MEMORY_KIB: u32 = 16_384;
const ITERATIONS: u32 = 2;

fn verify_outcome(result: Result<bool, PasswordVerifyError>) -> Result<Outcome, String> {
    match result {
        Ok(true) => Ok(Outcome::Accepted),
        Ok(false) => Err("a correct password did not verify".into()),
        Err(PasswordVerifyError::Busy | PasswordVerifyError::HashRejected) => Ok(Outcome::Rejected),
        Err(other) => Err(format!("verify: {other}")),
    }
}

/// 128 个调用方争抢 32 个 Argon2 名额，其余立即 `Busy`；每 8 次有 1 次提交内存参数翻倍的 hash，
/// 在运行 Argon2 之前按单次工作量上限以 `HashRejected` 拒绝。
pub(crate) async fn password(window: Duration) -> Result<Report, String> {
    let repository = repository(&[
        ("auth.password.max_concurrency", json!(CONCURRENCY)),
        ("auth.password.max_memory_kib", json!(MEMORY_KIB)),
        ("auth.password.max_iterations", json!(ITERATIONS)),
        ("auth.password.hash_memory_kib", json!(MEMORY_KIB)),
    ])?;
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(repository)
        .map_err(|error| error.to_string())?;
    manager
        .register(AuthPlugin::new())
        .map_err(|error| error.to_string())?;
    manager.boot().await.map_err(|error| error.to_string())?;
    let verifier = manager
        .app_state()
        .require::<PasswordVerifier>()
        .map_err(|error| error.to_string())?;
    let params = Params::new(MEMORY_KIB, ITERATIONS, 1, None).map_err(|error| error.to_string())?;
    let hash = Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_with_salt(PASSWORD.as_bytes(), b"kxed-saturate-16")
        .map_err(|error| error.to_string())?
        .to_string();
    let over_budget = hash.replacen(
        &format!("m={MEMORY_KIB}"),
        &format!("m={}", MEMORY_KIB * 2),
        1,
    );
    if over_budget == hash {
        return Err("the Argon2 hash did not carry the expected memory parameter".into());
    }
    let turn = Arc::new(AtomicU64::new(0));
    let load = {
        let (verifier, hash) = (verifier.clone(), hash.clone());
        move || -> LoadFuture {
            let verifier = verifier.clone();
            let encoded = if turn.fetch_add(1, Ordering::Relaxed).is_multiple_of(8) {
                over_budget.clone()
            } else {
                hash.clone()
            };
            Box::pin(async move {
                let result = verifier.verify(SecretString::from(PASSWORD), encoded).await;
                verify_outcome(result)
            })
        }
    };
    let probe = {
        let (verifier, hash) = (verifier.clone(), hash.clone());
        async move {
            match verifier.verify(SecretString::from(PASSWORD), hash).await {
                Ok(true) => Ok(()),
                other => Err(format!("recovered verification returned {other:?}")),
            }
        }
    };
    // 被接纳的一次校验是一轮 16MiB、2 遍的 Argon2，外加 worker 少于 32 个时在进程 blocking 队列里的等待。
    let plan = Plan {
        concurrency: 128,
        p99_limit: Duration::from_secs(1),
        overflow: Overflow::Rejects,
    };
    let report = saturate(window, plan, load, probe).await;
    let shutdown = manager.shutdown().await.map_err(|error| error.to_string());
    let report = report?;
    shutdown.map(|()| report)
}
