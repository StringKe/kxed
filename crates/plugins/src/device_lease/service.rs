use crate::cache::Cache;
use crate::device_lease::DeviceLeaseError;
use kxed_core::plugin::AppState;
use kxed_core::push_spi::{InstalledUserPush, UserNotice};
use kxed_core::{CloseReason, SharedConnectionControl, Uid};
use std::sync::Arc;
use std::time::Duration;

/// 租约 key 的前缀；key 是它加 uid 的十六进制，与业务缓存分开。
const PREFIX: &str = "device-lease:";

/// 一次已取得的操作权租约凭证。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lease {
    uid: Uid,
    device: String,
}

impl Lease {
    /// 租约所属的用户标识。
    pub fn uid(&self) -> &Uid {
        &self.uid
    }

    /// 持有该租约的设备标识。
    pub fn device(&self) -> &str {
        &self.device
    }
}

/// 同账号多端互斥操作权租约服务：同一 [`Uid`] 同时仅一台设备持有租约，Redis 后端下跨进程共享，内存后端仅在单进程内生效。
#[derive(Clone)]
pub struct DeviceLease {
    cache: Arc<Cache>,
    state: AppState,
}

impl DeviceLease {
    pub(crate) fn new(cache: Arc<Cache>, state: AppState) -> Self {
        Self { cache, state }
    }

    /// 无人持有时取得操作权；本机已持有时续期；别的设备持有时返回 [`DeviceLeaseError::Taken`]。
    pub async fn acquire(
        &self,
        uid: &Uid,
        device: &str,
        ttl: Duration,
    ) -> Result<Lease, DeviceLeaseError> {
        let key = key(uid);
        if self.try_write(&key, None, device, ttl).await? {
            return Ok(self.lease(uid, device));
        }
        match self.holder(uid).await? {
            Some(holder) if holder == device => {
                self.renew(&self.lease(uid, device), ttl).await?;
                Ok(self.lease(uid, device))
            }
            Some(holder) => Err(DeviceLeaseError::Taken { holder }),
            // 拿到前一刻前者过期或释放：再试一次，仍失败就是又有设备抢到。
            None if self.try_write(&key, None, device, ttl).await? => Ok(self.lease(uid, device)),
            None => Err(DeviceLeaseError::Conflict),
        }
    }

    /// 只有 key 上仍是本设备时续期；被接管后返回 [`DeviceLeaseError::Lost`]。
    pub async fn renew(&self, lease: &Lease, ttl: Duration) -> Result<(), DeviceLeaseError> {
        let key = key(&lease.uid);
        if self
            .try_write(&key, Some(&lease.device), &lease.device, ttl)
            .await?
        {
            return Ok(());
        }
        Err(DeviceLeaseError::Lost)
    }

    /// 将操作权强制切换到 `device`；原持有者在线时推送被接管通知并断开连接，无持有者时等同 [`Self::acquire`]。
    pub async fn takeover(
        &self,
        uid: &Uid,
        device: &str,
        ttl: Duration,
    ) -> Result<Lease, DeviceLeaseError> {
        let Some(previous) = self.holder(uid).await? else {
            return self.acquire(uid, device, ttl).await;
        };
        if previous == device {
            self.renew(&self.lease(uid, device), ttl).await?;
            return Ok(self.lease(uid, device));
        }
        let key = key(uid);
        if !self.try_write(&key, Some(&previous), device, ttl).await? {
            return Err(DeviceLeaseError::Conflict);
        }
        self.evict(uid, &previous).await;
        Ok(self.lease(uid, device))
    }

    /// 当前持有者的设备标识；租约不存在或已到期时是 `None`。
    pub async fn holder(&self, uid: &Uid) -> Result<Option<String>, DeviceLeaseError> {
        let value = self.cache.get(&key(uid)).await?;
        Ok(value.map(|bytes| String::from_utf8_lossy(&bytes).into_owned()))
    }

    fn lease(&self, uid: &Uid, device: &str) -> Lease {
        Lease {
            uid: uid.clone(),
            device: device.to_owned(),
        }
    }

    async fn try_write(
        &self,
        key: &str,
        expected: Option<&str>,
        device: &str,
        ttl: Duration,
    ) -> Result<bool, DeviceLeaseError> {
        let expected = expected.map(str::as_bytes);
        Ok(self
            .cache
            .compare_and_swap(key, expected, device.as_bytes().to_vec(), ttl)
            .await?)
    }

    /// 推送先于断连：让旧设备在连接被关闭前收到被接管通知；旧设备离线或没有装 Presence、Notification 时跳过。
    async fn evict(&self, uid: &Uid, previous: &str) {
        if let Some(push) = self.state.get::<InstalledUserPush>() {
            let notice = UserNotice {
                id: format!("device-lease:{}", const_hex::encode(&uid.0)),
                name: "device.lease.taken".to_owned(),
                body: serde_json::json!({ "device": previous }),
            };
            if let Err(error) = push.push(&self.state, uid.clone(), notice).await {
                tracing::warn!(
                    device = previous,
                    ?error,
                    "device lease takeover notice was not delivered"
                );
            }
        }
        if let Some(control) = self.state.get::<SharedConnectionControl>() {
            if let Err(reject) = control.disconnect_user(uid, CloseReason::PolicyViolation) {
                tracing::warn!(
                    device = previous,
                    reason = ?reject,
                    "device lease takeover could not disconnect the previous holder"
                );
            }
        }
    }
}

fn key(uid: &Uid) -> String {
    format!("{PREFIX}{}", const_hex::encode(&uid.0))
}
