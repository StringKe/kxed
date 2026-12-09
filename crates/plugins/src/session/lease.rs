//! 同账号多端互斥操作权租约服务（从原 `plugins::device_lease` 合并入 `plugins::session::lease`）。

use crate::cache::{Cache, CacheCapability, CacheError};
use kxed_core::plugin::{
    AppState, Plugin, PluginCapability, PluginDeclaration, PluginResult, PluginRun,
};
use kxed_core::push_spi::{InstalledUserPush, UserNotice};
use kxed_core::{
    call_failure_error_of, AppCtx, AppErr, CallFailure, CloseReason, FailureClass,
    SharedConnectionControl, StatusCode, Uid,
};
use std::sync::Arc;
use std::time::Duration;

/// 租约 key 的前缀；key 是它加 uid 的十六进制，与业务缓存分开。
const PREFIX: &str = "device-lease:";

/// 设备操作权租约操作失败的业务结局或底层缓存错误。
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum DeviceLeaseError {
    /// 操作权当前由另一台设备 `holder` 持有。
    #[error("the operation right is held by device {holder}")]
    Taken { holder: String },
    /// 当前设备已失去操作权（过期或被其他设备接管）。
    #[error("this device no longer holds the operation right")]
    Lost,
    /// 接管或竞争期间持有者发生并发变更。
    #[error("another device changed the holder during the takeover; retry")]
    Conflict,
    /// 底层缓存读写失败。
    #[error(transparent)]
    Cache(#[from] CacheError),
}

impl CallFailure for DeviceLeaseError {
    fn code(&self) -> &'static str {
        match self {
            Self::Taken { .. } => "device_lease_taken",
            Self::Lost => "device_lease_lost",
            Self::Conflict => "device_lease_conflict",
            Self::Cache(error) => error.code(),
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::Taken { .. } | Self::Lost | Self::Conflict => FailureClass::Settled,
            Self::Cache(error) => error.class(),
        }
    }
}

impl From<DeviceLeaseError> for AppErr {
    fn from(error: DeviceLeaseError) -> Self {
        match error {
            DeviceLeaseError::Cache(error) => error.into(),
            other => call_failure_error_of(&other, StatusCode::CONFLICT),
        }
    }
}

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

/// 从任意持有 [`AppCtx`] 的上下文获取 [`DeviceLease`]；未安装 [`DeviceLeasePlugin`] 时返回 500 `state_not_registered`。
pub trait AppCtxDeviceLease {
    /// 返回应用注册的 [`DeviceLease`] 服务句柄。
    fn device_lease(&self) -> Result<Arc<DeviceLease>, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxDeviceLease for C {
    #[track_caller]
    fn device_lease(&self) -> Result<Arc<DeviceLease>, AppErr> {
        self.as_ref().require_state::<DeviceLease>()
    }
}

/// 声明多端唯一操作权租约已就绪的能力标记。
#[derive(Clone, Copy, Debug, Default)]
pub struct DeviceLeaseCapability;

impl PluginCapability for DeviceLeaseCapability {}

/// 注册 [`DeviceLease`] 服务的插件；租约存储在 [`CachePlugin`](crate::cache::CachePlugin) 选定的后端中，Redis 后端下全集群共享。
#[derive(Default)]
pub struct DeviceLeasePlugin {
    _private: (),
}

impl DeviceLeasePlugin {
    /// 创建 [`DeviceLeasePlugin`] 实例。
    pub fn new() -> Self {
        Self::default()
    }
}

impl Plugin for DeviceLeasePlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies
            .require_capability::<CacheCapability>()
            .provide_capability::<DeviceLeaseCapability>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let cache = ctx.require_state::<Cache>()?;
        let _lease = ctx.provide(DeviceLease::new(cache, ctx.app_state()))?;
        Ok(())
    }
}
