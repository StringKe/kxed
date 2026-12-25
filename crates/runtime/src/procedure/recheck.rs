//! 流式 query 与 subscription 在流期间复查 role、permission、`can` 与 `Found`：身份由传输层每秒复查，授权每 [`AUTHZ_RECHECK_EVERY`] 个身份间隔复查一次，撤销权限后最迟这么久流关闭。读取量见 `docs/reference/LIMITS.md`。
//! 同一会话对同一记录的多条流相位相同，复查合并成一次 `grants` 与按主键的读取。

use super::auth::gate::{Admitted, grant, scoped};
use super::{Checks, ProcedureRegistration};
use futures_util::future::{BoxFuture, FutureExt, Shared};
use futures_util::stream::{BoxStream, StreamExt};
use kxed_core::stream_guard::{REVALIDATE_INTERVAL, UNAVAILABLE_GRACE_CHECKS};
use kxed_core::{AppCtx, AppErr, Identity, StatusCode};
use serde_json::Value;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, Weak};
use tokio::time::{Instant, MissedTickBehavior};

/// 授权复查的间隔是身份复查的这么多倍：`grants` 每次调用 `GuardAccess`，`Found` 是一次按主键的读取。
pub const AUTHZ_RECHECK_EVERY: u32 = 15;

type Verdict = Shared<BoxFuture<'static, Result<(), AppErr>>>;

#[derive(PartialEq, Eq)]
struct Key {
    who: Option<Arc<Identity>>,
    name: &'static str,
    record: Option<Value>,
}

impl Hash for Key {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.name.hash(state);
        self.record.hash(state);
        if let Some(who) = &self.who {
            who.guard().as_str().hash(state);
            who.subject().hash(state);
            who.tenant().hash(state);
            who.auth_session().hash(state);
            who.credential_id().hash(state);
        }
    }
}

#[derive(Default)]
struct ChecksByApp(Mutex<HashMap<Arc<Key>, Weak<Group>>>);

struct Group {
    owner: Arc<ChecksByApp>,
    key: Arc<Key>,
    first: Instant,
    recent: Mutex<Option<(Instant, Verdict)>>,
}

impl Group {
    fn join(check: &Recheck) -> Arc<Self> {
        let state = check.ctx.app_state();
        let owner = state
            .get::<ChecksByApp>()
            .or_else(|| {
                state
                    .insert("kxed", ChecksByApp::default())
                    .ok()
                    .or_else(|| state.get())
            })
            .unwrap_or_default();
        let key = Key {
            who: check.who.clone(),
            name: check.registration.descriptor.name,
            record: check.key.clone(),
        };
        let mut entries = owner
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(group) = entries.get(&key).and_then(Weak::upgrade) {
            return group;
        }
        let mut hasher = DefaultHasher::new();
        key.hash(&mut hasher);
        let phase = (hasher.finish() % u64::from(AUTHZ_RECHECK_EVERY)) as u32 + 1;
        let group = Arc::new(Self {
            owner: owner.clone(),
            key: Arc::new(key),
            first: Instant::now() + REVALIDATE_INTERVAL * phase,
            recent: Mutex::default(),
        });
        entries.insert(group.key.clone(), Arc::downgrade(&group));
        group
    }

    fn next_tick(&self, now: Instant) -> Instant {
        if now < self.first {
            return self.first;
        }
        let period = REVALIDATE_INTERVAL * AUTHZ_RECHECK_EVERY;
        let offset = (now - self.first).as_nanos() % period.as_nanos();
        now + (period - std::time::Duration::from_nanos(offset as u64))
    }

    fn verdict(&self, check: &Recheck) -> Verdict {
        let mut recent = self
            .recent
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = Instant::now();
        if let Some((expires, verdict)) = recent.as_ref() {
            if verdict.peek().is_none() || now < *expires {
                return verdict.clone();
            }
        }
        let verdict = check.clone().run().boxed().shared();
        let expires = self.next_tick(now).min(now + REVALIDATE_INTERVAL);
        *recent = Some((expires, verdict.clone()));
        verdict
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        let mut entries = self
            .owner
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if entries
            .get(&self.key)
            .is_some_and(|current| std::ptr::eq(current.as_ptr(), self))
        {
            entries.remove(&self.key);
        }
    }
}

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
}

pub(super) fn rechecked<T: Send + 'static>(
    stream: BoxStream<'static, Result<T, AppErr>>,
    recheck: Recheck,
) -> BoxStream<'static, Result<T, AppErr>> {
    let period = REVALIDATE_INTERVAL * AUTHZ_RECHECK_EVERY;
    let group = Group::join(&recheck);
    let mut ticks = tokio::time::interval_at(group.next_tick(Instant::now()), period);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let state = (stream, ticks, recheck, group, 0_u32, false);
    futures_util::stream::unfold(state, |(mut stream, mut ticks, recheck, group, mut unavailable, ended)| async move {
        if ended {
            return None;
        }
        loop {
            tokio::select! {
                biased;
                _ = ticks.tick() => match group.verdict(&recheck).await {
                    Ok(()) => unavailable = 0,
                    Err(error) if error.status() == StatusCode::SERVICE_UNAVAILABLE && unavailable + 1 < UNAVAILABLE_GRACE_CHECKS => unavailable += 1,
                    Err(error) => return Some((Err(error), (stream, ticks, recheck, group, unavailable, true))),
                },
                item = stream.next() => {
                    let item = item?;
                    return Some((item, (stream, ticks, recheck, group, unavailable, false)));
                }
            }
        }
    })
    .boxed()
}
