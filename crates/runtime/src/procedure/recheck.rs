//! 流式 query 与 subscription 在流期间复查 role、permission、`can` 与 `Found`：身份由传输层每秒复查，授权每 [`AUTHZ_RECHECK_EVERY`] 个身份间隔复查一次，撤销权限后最迟这么久流关闭。读取量见 `docs/reference/LIMITS.md`。
//! 同一会话对同一记录的多条流相位相同，复查合并成一次 `grants` 与按主键的读取。

use super::auth::gate::{grant, scoped, Admitted};
use super::{Checks, ProcedureRegistration};
use futures_util::future::{BoxFuture, FutureExt, Shared};
use futures_util::stream::{BoxStream, StreamExt};
use kxed_core::stream_guard::{REVALIDATE_INTERVAL, UNAVAILABLE_GRACE_CHECKS};
use kxed_core::{AppCtx, AppErr, Identity, StatusCode};
use serde_json::Value;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use tokio::time::{Instant, MissedTickBehavior};

/// 授权复查的间隔是身份复查的这么多倍：`grants` 每次调用 `GuardAccess`，`Found` 是一次按主键的读取。
pub const AUTHZ_RECHECK_EVERY: u32 = 15;

type Verdict = Shared<BoxFuture<'static, Result<(), AppErr>>>;

/// 正在进行或刚完成的复查，键是 (会话、procedure、记录)。同一时刻到点的多条流等同一个结果。
static RECENT: LazyLock<Mutex<HashMap<String, (Instant, Verdict)>>> = LazyLock::new(Mutex::default);

/// 一次复查需要的全部输入：调用方身份、绑定记录的 `id` 与登记项。
#[derive(Clone)]
pub(super) struct Recheck {
    pub(super) ctx: AppCtx,
    pub(super) who: Option<Arc<Identity>>,
    pub(super) key: Option<Value>,
    pub(super) registration: &'static ProcedureRegistration,
}

impl Recheck {
    /// 每次新建请求上下文：同一请求里缓存的 `grants` 不能代表撤销之后的权限。
    async fn run(self) -> Result<(), AppErr> {
        let admitted = scoped(&self.ctx, self.who.clone(), None, true)?;
        grant(&admitted, &self.registration.descriptor.access).await?;
        self.bound(&admitted).await
    }

    async fn bound(&self, admitted: &Admitted) -> Result<(), AppErr> {
        let Some(key) = &self.key else {
            return Ok(());
        };
        let rows =
            (self.registration.admit)(&admitted.scope, vec![key.clone()], Checks { policy: true })
                .await?;
        if rows.first().copied().unwrap_or(false) {
            Ok(())
        } else {
            Err(AppErr::not_found())
        }
    }

    /// 同一会话同一记录的复查共用一次取数：已有进行中或不足一个身份间隔的结果就等它，否则发起新的。
    async fn shared(&self) -> Result<(), AppErr> {
        let key = self.slot();
        let verdict = {
            let mut recent = RECENT
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let now = Instant::now();
            recent.retain(|_, (at, verdict)| {
                verdict.peek().is_none() || now.saturating_duration_since(*at) < REVALIDATE_INTERVAL
            });
            match recent.get(&key) {
                Some((_, verdict)) => verdict.clone(),
                None => {
                    let verdict = self.clone().run().boxed().shared();
                    recent.insert(key, (now, verdict.clone()));
                    verdict
                }
            }
        };
        verdict.await
    }

    /// 会话由认证会话标识，没有时由 guard、subject 与租户标识；记录由 procedure 名与主键标识。
    fn slot(&self) -> String {
        let who = self.who.as_deref().map_or_else(String::new, |who| {
            format!(
                "{}:{}:{}:{}:{}:{}:{}",
                who.guard().as_str().len(),
                who.guard(),
                who.subject().len(),
                who.subject(),
                who.tenant().unwrap_or(""),
                who.auth_session().unwrap_or(""),
                who.credential_id().unwrap_or(""),
            )
        });
        let key = self.key.as_ref().map(Value::to_string).unwrap_or_default();
        format!("{who}|{}|{key}", self.registration.descriptor.name)
    }

    /// 相位只取决于会话与记录：同一会话同一记录的流在同一时刻到点，错开的是不同会话与不同记录。
    fn phase(&self) -> u32 {
        let mut hasher = DefaultHasher::new();
        self.slot().hash(&mut hasher);
        (hasher.finish() % u64::from(AUTHZ_RECHECK_EVERY)) as u32
    }
}

/// 第一次复查落在 `(0, AUTHZ_RECHECK_EVERY]` 个间隔内，且与同一会话同一记录的其他流对齐到同一个绝对时刻。
fn first_tick(phase: u32) -> Instant {
    static ANCHOR: OnceLock<Instant> = OnceLock::new();
    let period = REVALIDATE_INTERVAL * AUTHZ_RECHECK_EVERY;
    let now = Instant::now();
    let anchor = *ANCHOR.get_or_init(|| now);
    let into_period = now.saturating_duration_since(anchor).as_nanos() % period.as_nanos();
    let target = (REVALIDATE_INTERVAL * phase).as_nanos();
    let wait = (target + period.as_nanos() - into_period) % period.as_nanos();
    let wait = if wait == 0 { period.as_nanos() } else { wait };
    now + std::time::Duration::from_nanos(wait as u64)
}

pub(super) fn rechecked<T: Send + 'static>(
    stream: BoxStream<'static, Result<T, AppErr>>,
    recheck: Recheck,
) -> BoxStream<'static, Result<T, AppErr>> {
    let period = REVALIDATE_INTERVAL * AUTHZ_RECHECK_EVERY;
    let mut ticks = tokio::time::interval_at(first_tick(recheck.phase()), period);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let state = (stream, ticks, recheck, 0_u32, false);
    futures_util::stream::unfold(state, |(mut stream, mut ticks, recheck, mut unavailable, ended)| async move {
        if ended {
            return None;
        }
        loop {
            tokio::select! {
                biased;
                _ = ticks.tick() => match recheck.shared().await {
                    Ok(()) => unavailable = 0,
                    Err(error) if error.status() == StatusCode::SERVICE_UNAVAILABLE && unavailable + 1 < UNAVAILABLE_GRACE_CHECKS => unavailable += 1,
                    Err(error) => return Some((Err(error), (stream, ticks, recheck, unavailable, true))),
                },
                item = stream.next() => {
                    let item = item?;
                    return Some((item, (stream, ticks, recheck, unavailable, false)));
                }
            }
        }
    })
    .boxed()
}
