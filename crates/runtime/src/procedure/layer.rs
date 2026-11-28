use super::{registry, ProcedureDescriptor};
use futures_util::future::BoxFuture;
use kxed_core::{AppCtx, AppErr};
use std::any::Any;
use std::collections::BTreeMap;
use std::net::IpAddr;
use std::sync::Arc;

/// 入口层按谁计数：登录调用方是 `(guard, subject, tenant)`，匿名调用方是客户端 IP。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayerKey {
    Caller {
        guard: String,
        subject: String,
        tenant: Option<String>,
    },
    Ip(IpAddr),
}

impl LayerKey {
    /// guard、subject 与 tenant 各段带长度前缀，段内的分隔符不会让两个调用方拼出同一个键；与 `IdempotencyKeyHeader::scope` 的格式不同，两个键不互通。
    pub fn as_text(&self) -> String {
        match self {
            Self::Caller {
                guard,
                subject,
                tenant,
            } => {
                let tenant = tenant.as_deref().unwrap_or("");
                format!(
                    "{}:{guard}{}:{subject}{}:{tenant}",
                    guard.len(),
                    subject.len(),
                    tenant.len()
                )
            }
            Self::Ip(ip) => format!("ip:{ip}"),
        }
    }
}

/// 写在宏属性上、由 plugin 提供运行时的入口层，如 security 的 `rate_limit`；只在对外入口的最外层执行一次。
pub trait ProcedureLayer: Send + Sync + 'static {
    /// 启动期核对属性里的值是不是本层接受的类型。
    fn accepts(&self, argument: &(dyn Any + Send + Sync)) -> Result<(), String>;

    /// 进对外描述的说明，如限流的次数与周期；返回 None 时描述里没有这一层。
    fn describe(&self, argument: &(dyn Any + Send + Sync)) -> Option<serde_json::Value> {
        let _ = argument;
        None
    }

    fn before<'a>(
        &'a self,
        ctx: &'a AppCtx,
        procedure: &'static ProcedureDescriptor,
        key: &'a LayerKey,
        argument: &'static (dyn Any + Send + Sync),
    ) -> BoxFuture<'a, Result<(), AppErr>>;
}

/// 按名字登记的入口层，由提供它们的 plugin 在 `build` 时发布。
#[derive(Clone, Default)]
pub struct ProcedureLayers {
    layers: BTreeMap<&'static str, Arc<dyn ProcedureLayer>>,
}

impl ProcedureLayers {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with(mut self, name: &'static str, layer: impl ProcedureLayer) -> Self {
        self.layers.insert(name, Arc::new(layer));
        self
    }

    pub fn get(&self, name: &str) -> Option<&Arc<dyn ProcedureLayer>> {
        self.layers.get(name)
    }

    /// 每个 procedure 用到的层都要已登记且接受属性里的值，否则启动失败；`layers` 为 None 表示没有 plugin 发布任何层。
    pub fn verify(layers: Option<&Self>) -> Result<(), String> {
        for registration in registry::procedures() {
            let descriptor = registration.descriptor;
            for used in descriptor.layers {
                let Some(layer) = layers.and_then(|layers| layers.get(used.name)) else {
                    return Err(format!(
                        "procedure `{}` ({}) uses `{}`, but no plugin registers that layer; register the plugin that provides it (rate_limit comes from SecurityPlugin)",
                        descriptor.name, descriptor.source, used.name
                    ));
                };
                layer.accepts((used.argument)()).map_err(|reason| {
                    format!(
                        "procedure `{}` ({}): `{}` {reason}",
                        descriptor.name, descriptor.source, used.name
                    )
                })?;
            }
        }
        Ok(())
    }
}

impl std::fmt::Debug for ProcedureLayers {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_list().entries(self.layers.keys()).finish()
    }
}
