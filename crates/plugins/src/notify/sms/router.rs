use super::{
    SmsCapabilities, SmsDeliveryReceipt, SmsDeliveryReport, SmsError, SmsMessage, SmsOutcome,
    SmsProvider, SmsReceiptResolver, SmsSendFuture,
};
use kxed_core::plugin::PluginDeclaration;
use kxed_core::AppCtx;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use std::time::Instant;

const WILDCARD: &str = "*";

/// 单次通道尝试的审计轨迹。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SmsAttemptTrace {
    pub attempt_index: usize,
    pub channel: String,
    pub outcome: SmsOutcome,
    pub latency_ms: u64,
}

/// 路由发送汇总结果：包含最终命中通道、三态结局与完整尝试轨迹。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SmsDispatchResult {
    pub channel: Option<String>,
    pub final_outcome: SmsOutcome,
    pub attempts: Vec<SmsAttemptTrace>,
}

impl SmsDispatchResult {
    #[must_use]
    pub fn is_accepted(&self) -> bool {
        matches!(self.final_outcome, SmsOutcome::Accepted(_))
    }

    #[must_use]
    pub fn is_rejected(&self) -> bool {
        matches!(self.final_outcome, SmsOutcome::Rejected { .. })
    }

    #[must_use]
    pub fn is_uncertain(&self) -> bool {
        matches!(self.final_outcome, SmsOutcome::Uncertain { .. })
    }
}

/// 协议无关的多通道短信路由器与故障切换器。
/// 仅在通道明确返回 `Rejected`（或未注册）时切换备通道；`Accepted` 与 `Uncertain` 立即短路返回。
#[derive(Clone, Default)]
pub struct SmsRouter {
    providers: BTreeMap<String, Arc<dyn SmsProvider>>,
    receipt_resolvers: BTreeMap<String, Arc<dyn SmsReceiptResolver>>,
    routes: BTreeMap<(String, String), Vec<String>>,
    default_route: Vec<String>,
}

impl fmt::Debug for SmsRouter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let providers: Vec<&str> = self.providers.keys().map(String::as_str).collect();
        let resolvers: Vec<&str> = self.receipt_resolvers.keys().map(String::as_str).collect();
        f.debug_struct("SmsRouter")
            .field("providers", &providers)
            .field("receipt_resolvers", &resolvers)
            .field("routes", &self.routes)
            .field("default_route", &self.default_route)
            .finish()
    }
}

impl SmsRouter {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(
        &mut self,
        channel: impl Into<String>,
        provider: Arc<dyn SmsProvider>,
    ) -> &mut Self {
        self.providers.insert(channel.into(), provider);
        self
    }

    #[must_use]
    pub fn with_provider(
        mut self,
        channel: impl Into<String>,
        provider: Arc<dyn SmsProvider>,
    ) -> Self {
        self.register(channel, provider);
        self
    }

    pub fn register_receipt_resolver(
        &mut self,
        channel: impl Into<String>,
        resolver: Arc<dyn SmsReceiptResolver>,
    ) -> &mut Self {
        self.receipt_resolvers.insert(channel.into(), resolver);
        self
    }

    #[must_use]
    pub fn with_receipt_resolver(
        mut self,
        channel: impl Into<String>,
        resolver: Arc<dyn SmsReceiptResolver>,
    ) -> Self {
        self.register_receipt_resolver(channel, resolver);
        self
    }

    #[must_use]
    pub fn capabilities(&self, channel: &str) -> Option<SmsCapabilities> {
        self.receipt_resolvers
            .get(channel)
            .map(|r| r.capabilities())
    }

    pub fn set_route(
        &mut self,
        region: impl Into<String>,
        scene: impl Into<String>,
        channels: impl IntoIterator<Item = impl Into<String>>,
    ) -> &mut Self {
        let key = (normalize_key(&region.into()), normalize_key(&scene.into()));
        self.routes
            .insert(key, channels.into_iter().map(Into::into).collect());
        self
    }

    pub fn set_region_default(
        &mut self,
        region: impl Into<String>,
        channels: impl IntoIterator<Item = impl Into<String>>,
    ) -> &mut Self {
        self.set_route(region, WILDCARD, channels)
    }

    pub fn set_scene_default(
        &mut self,
        scene: impl Into<String>,
        channels: impl IntoIterator<Item = impl Into<String>>,
    ) -> &mut Self {
        self.set_route(WILDCARD, scene, channels)
    }

    pub fn set_default_route(
        &mut self,
        channels: impl IntoIterator<Item = impl Into<String>>,
    ) -> &mut Self {
        self.default_route = channels.into_iter().map(Into::into).collect();
        self
    }

    /// 严格按 4 级优先级解析候选通道：`(region, scene)` -> `(region, "*")` -> `("*", scene)` -> `default_route`。
    #[must_use]
    pub fn resolve_channels(&self, region: &str, scene: &str) -> &[String] {
        let r = normalize_key(region);
        let s = normalize_key(scene);
        let keys = [
            (r.clone(), s.clone()),
            (r, WILDCARD.into()),
            (WILDCARD.into(), s),
        ];
        keys.iter()
            .find_map(|k| self.routes.get(k).filter(|v| !v.is_empty()))
            .map_or(&self.default_route, Vec::as_slice)
    }

    pub async fn send_routed(
        &self,
        ctx: &AppCtx,
        region: &str,
        scene: &str,
        message: &SmsMessage,
    ) -> Result<SmsDispatchResult, SmsError> {
        let channels = self.resolve_channels(region, scene);
        self.dispatch_channels(ctx, channels, message).await
    }

    pub async fn send_via(
        &self,
        ctx: &AppCtx,
        channel: &str,
        message: &SmsMessage,
    ) -> Result<SmsDispatchResult, SmsError> {
        let channels = [channel.to_owned()];
        self.dispatch_channels(ctx, &channels, message).await
    }

    pub async fn query_report(
        &self,
        ctx: &AppCtx,
        channel: &str,
        provider_message_id: &str,
    ) -> Result<SmsDeliveryReport, SmsError> {
        self.resolver(channel)?
            .query_report(ctx, provider_message_id)
            .await
    }

    pub fn parse_receipts(
        &self,
        channel: &str,
        raw_body: &str,
    ) -> Result<Vec<SmsDeliveryReceipt>, SmsError> {
        self.resolver(channel)?.parse_receipts(raw_body)
    }

    fn resolver(&self, channel: &str) -> Result<&Arc<dyn SmsReceiptResolver>, SmsError> {
        self.receipt_resolvers.get(channel).ok_or_else(|| {
            SmsError::ProviderFailed(format!("receipt resolver `{channel}` not registered"))
        })
    }

    async fn dispatch_channels(
        &self,
        ctx: &AppCtx,
        channels: &[String],
        message: &SmsMessage,
    ) -> Result<SmsDispatchResult, SmsError> {
        message.validate()?;
        let mut attempts = Vec::with_capacity(channels.len());
        let mut last_rejected: Option<(String, SmsOutcome)> = None;

        for (idx, ch) in channels.iter().enumerate() {
            let (outcome, latency_ms) = match self.providers.get(ch) {
                Some(provider) => {
                    let started = Instant::now();
                    let outcome = provider.send(ctx, message).await?;
                    let ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                    (outcome, ms)
                }
                None => (
                    SmsOutcome::rejected_permanent(format!("channel_not_registered:{ch}")),
                    0,
                ),
            };
            attempts.push(SmsAttemptTrace {
                attempt_index: idx + 1,
                channel: ch.clone(),
                outcome: outcome.clone(),
                latency_ms,
            });
            match outcome {
                SmsOutcome::Accepted(_) | SmsOutcome::Uncertain { .. } => {
                    return Ok(SmsDispatchResult {
                        channel: Some(ch.clone()),
                        final_outcome: outcome,
                        attempts,
                    });
                }
                SmsOutcome::Rejected { .. } => last_rejected = Some((ch.clone(), outcome)),
            }
        }

        let (channel, final_outcome) = last_rejected.map_or_else(
            || (None, SmsOutcome::rejected_permanent("no_route_configured")),
            |(c, o)| (Some(c), o),
        );
        Ok(SmsDispatchResult {
            channel,
            final_outcome,
            attempts,
        })
    }
}

impl SmsProvider for SmsRouter {
    fn name(&self) -> &str {
        "sms-router"
    }

    fn declare(&self, dependencies: &mut PluginDeclaration) {
        for provider in self.providers.values() {
            provider.declare(dependencies);
        }
    }

    fn send<'a>(&'a self, ctx: &'a AppCtx, message: &'a SmsMessage) -> SmsSendFuture<'a> {
        Box::pin(async move {
            let region = message.metadata.get("region").map_or("", String::as_str);
            let scene = message.metadata.get("scene").map_or("", String::as_str);
            Ok(self
                .send_routed(ctx, region, scene, message)
                .await?
                .final_outcome)
        })
    }
}

fn normalize_key(value: &str) -> String {
    value.trim().to_ascii_lowercase()
}
