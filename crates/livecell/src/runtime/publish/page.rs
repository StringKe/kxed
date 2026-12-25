//! 单个订阅页上的一次 `info`：排队名额、页锁期限、授权复查、panic 与超时的摘除规则都与浏览器命令相同。

use super::super::delivery::EffectDelivery;
use super::super::dispatch::write_fields;
use super::super::{
    LivecellRuntime, PageCell, PageState, RuntimeError, Snapshot, render_page, unwind,
};
use super::{TopicMessage, Turn};
use crate::live::EventOutput;
use crate::{
    Assets, Effect, EventCtx, LiveError, LiveErrorKind, RenderCtx, RenderOperation, StreamItem,
};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tokio::time::Instant;

/// 页锁内执行的一次推送回调：topic 消息与加载结果走 `info`，流元素走 `on_stream`。
pub(super) enum Callback<'m> {
    Info(&'m TopicMessage),
    Stream(StreamItem),
}

impl Callback<'_> {
    /// 日志里的来源：topic 与消息名，流是空 topic 加流的 key。
    fn label(&self) -> (&str, &str) {
        match self {
            Self::Info(message) => (&message.topic, &message.name),
            Self::Stream(item) => ("", item.key()),
        }
    }
}

/// 一次 `info` 的结局：产出待送达的输出、组件拒绝（page 保持原状），或 page 已被摘除。
pub(super) enum InfoRun {
    Output(Box<EventOutput>),
    Rejected,
    Retired,
}

impl LivecellRuntime {
    pub(super) async fn deliver_info(
        &self,
        page: String,
        cell: Arc<PageCell>,
        turn: Turn,
        message: Arc<TopicMessage>,
    ) {
        let limits = self.inner.config;
        let Ok(_queued) = cell.enqueue(
            limits.max_queued_commands_per_page,
            limits.max_queued_commands_per_session,
        ) else {
            self.inner
                .counters
                .command_busy
                .fetch_add(1, Ordering::Relaxed);
            tracing::debug!(target: "kxed::livecell", page = %page, topic = %message.topic, "livecell page command queue is full; the topic message was not delivered to it");
            return;
        };
        let deadline = Instant::now() + limits.command_timeout;
        let Ok(mut state) = tokio::time::timeout_at(deadline, turn.acquire()).await else {
            let _ = self.lock_timed_out(&page);
            return;
        };
        if state.retired {
            return;
        }
        // 与命令同一判据：排队耗掉过半期限再执行，到期摘除的代价只因排队。
        if deadline.saturating_duration_since(Instant::now()) < limits.command_timeout / 2 {
            let _ = self.lock_timed_out(&page);
            return;
        }
        let viewer = state.viewer.clone();
        match self.authorize_page(&cell, &viewer).await {
            Ok(()) => {}
            Err(RuntimeError::Forbidden) => return self.retire_after_info(&page, &mut state).await,
            Err(_) => return,
        }
        let callback = Callback::Info(&message);
        let mut views = crate::AssetCollector::new();
        if let InfoRun::Output(output) = self
            .run_info(&page, &mut state, callback, deadline, &mut views)
            .await
        {
            self.send_info_output(&page, &mut state, *output, views.finish())
                .await;
        }
    }

    /// 在已持页锁、已复查授权的 page 上执行一次 `info`。panic、超时与 `Forbidden` 摘除 page，其余错误只记日志。
    pub(super) async fn run_info(
        &self,
        page: &str,
        state: &mut PageState,
        callback: Callback<'_>,
        deadline: Instant,
        views: &mut crate::AssetCollector,
    ) -> InfoRun {
        let viewer = state.viewer.clone();
        let (topic, name) = callback.label();
        let (topic, name) = (topic.to_owned(), name.to_owned());
        let mut ctx = EventCtx::new(&viewer)
            .with_language(self.inner.language(state.locale.clone()))
            .with_runner(self.procedure_runner());
        ctx.set_fields(Some((state.field_store.clone(), state.collections.clone())));
        let outcome = tokio::time::timeout_at(
            deadline,
            crate::live::within(
                self.procedure_runner(),
                &viewer,
                unwind::guarded(async {
                    match callback {
                        Callback::Info(message) => state.component.info(message, &mut ctx).await,
                        Callback::Stream(item) => state.component.on_stream(item, &mut ctx).await,
                    }
                }),
            ),
        )
        .await;
        let result = match outcome {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => {
                tracing::error!(target: "kxed::livecell", page = %page, topic = %topic, name = %name, "livecell component panicked in info or on_stream; retiring the page");
                self.retire_after_info(page, state).await;
                return InfoRun::Retired;
            }
            Err(_) => {
                self.record_info_timeout(page, &topic);
                self.retire_after_info(page, state).await;
                return InfoRun::Retired;
            }
        };
        ctx.set_fields(None);
        let writes = ctx.take_field_writes();
        if let Err(error) = result {
            if error.kind() == LiveErrorKind::Forbidden {
                self.retire_after_info(page, state).await;
                return InfoRun::Retired;
            }
            self.warn_info_failure(page, (&topic, &name), &error);
            return InfoRun::Rejected;
        }
        if write_fields(state, writes, &[], self.inner.config.max_field_store_bytes).is_err() {
            tracing::warn!(target: "kxed::livecell", page = %page, topic = %topic, "livecell info field writes exceed the field store limit and were not all applied");
        }
        let output = ctx.into_output();
        views.extend_assets(&output.view_assets);
        views.extend_assets(&output.retained_view_assets);
        InfoRun::Output(Box::new(output))
    }

    /// 整页重渲染。push 送达前若有命令推进过 revision，`push_response` 按当时状态再调一次。
    pub(in crate::runtime) async fn render_published(
        &self,
        page: &str,
        state: &mut PageState,
    ) -> Result<EffectDelivery, RuntimeError> {
        let (html, assets, view_assets) = self.render_published_html(page, state).await?;
        state.last_morph_patch_seq = Some(state.patch_seq);
        Ok(EffectDelivery {
            effect: Effect::Morph {
                target: page.to_string(),
                html,
            },
            assets,
            view_assets,
        })
    }

    /// 命令之外的渲染没有 dispatch 的 panic 边界：panic 穿出会中止连接或加载任务，page 留在表里却丢了敏感字段登记。这里与命令同样摘除 page。
    pub(in crate::runtime) async fn render_published_html(
        &self,
        page: &str,
        state: &mut PageState,
    ) -> Result<(String, Assets, kxed_view::Assets), RuntimeError> {
        let mut known_sensitive = std::mem::take(&mut state.sensitive);
        let mut collections = Default::default();
        let language = self.inner.language(state.locale.clone());
        let rendered = unwind::guarded_sync(|| {
            let rendered = render_page(
                &state.component,
                &mut state.reactive,
                RenderCtx::new(page, state.revision),
                &state.viewer,
                RenderOperation::Event,
                &state.field_store,
                Snapshot {
                    restore: self.inner.is_recovery_enabled(),
                    max_store_bytes: self.inner.max_store_bytes(),
                    known_sensitive: &mut known_sensitive,
                    collections: &mut collections,
                    long: &mut state.long,
                    language: &language,
                    push_transport: state.push_transport,
                    #[cfg(feature = "sdui")]
                    rich_text: self.rich_text_settings(),
                },
            );
            let assets = Assets::default()
                .styles(state.component.styles())
                .scripts(state.component.scripts());
            (rendered.html, assets, rendered.view_assets)
        });
        let Ok(rendered) = rendered else {
            tracing::error!(target: "kxed::livecell", page = %page, "livecell component panicked while rendering a pushed page; retiring the page");
            self.retire_after_info(page, state).await;
            return Err(RuntimeError::Component(LiveError::internal(
                "component panicked during render",
            )));
        };
        state.sensitive = known_sensitive;
        state.collections = Arc::new(collections);
        state.advance_render_epoch();
        state.invalidate_snapshot_baseline();
        state.last_html = Some(rendered.0.clone());
        state.patch_history.reset_evicted(state.patch_seq);
        Ok(rendered)
    }

    /// navigate、dispatch 与校验信息只属于命令回执，info 里没有可承载它们的响应，在这里丢弃。
    pub(super) async fn send_info_output(
        &self,
        page: &str,
        state: &mut PageState,
        mut output: EventOutput,
        view_assets: kxed_view::Assets,
    ) {
        let effects: Vec<Effect> = std::mem::take(&mut output.effects)
            .into_iter()
            .filter(|effect| !matches!(effect, Effect::Validation { .. } | Effect::Remount { .. }))
            .collect();
        let mut assets = std::mem::take(&mut output.assets);
        assets.extend(&output.retained_assets);
        self.start_once(page, state, std::mem::take(&mut output.streams));
        self.reconcile_streams(page, state);
        let drafts = std::mem::take(&mut output.notifications);
        let notification = self
            .inner
            .record_notifications(&state.session, page, drafts);
        let mut deliveries = Vec::with_capacity(output.appended.len() + effects.len() + 1);
        let local = |effect| {
            (
                EffectDelivery {
                    effect,
                    assets: assets.clone(),
                    view_assets: view_assets.clone(),
                },
                None,
            )
        };
        deliveries.extend(output.appended.into_iter().map(local));
        if output.render_page {
            let Ok(rendered) = self.render_published(page, state).await else {
                return;
            };
            deliveries.push((rendered, Some(state.revision)));
        }
        // 整页渲染在送达时可能按当时状态重做、换掉自己的 assets，局部 effect 各自带上 info 产出的 assets。
        deliveries.extend(effects.into_iter().map(local));
        match notification {
            Ok(Some(delivery)) => deliveries.push((delivery, None)),
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(target: "kxed::livecell", page = %page, error = %error, "livecell info notifications were not recorded");
            }
        }
        let Ok((_, channel)) = self.inner.session_lane(&state.session) else {
            return;
        };
        for (delivery, rendered_at) in deliveries {
            let bytes = match self.inner.delivery_bytes(&delivery) {
                Ok(bytes) => bytes,
                Err(error) => {
                    tracing::warn!(target: "kxed::livecell", page = %page, error = %error, "livecell info output exceeds the push limits and was not delivered");
                    continue;
                }
            };
            let delivery = Arc::new(delivery);
            self.inner.register_delivery(&delivery);
            let pages = [page.to_string()].into();
            channel.send_rendered(&self.inner, pages, delivery, bytes, rendered_at);
        }
    }

    /// 组件状态在 panic、超时或拒绝之后都不可信：与命令同样摘除，浏览器下一条命令按 page 已回收重挂。
    pub(super) async fn retire_after_info(&self, page: &str, state: &mut PageState) {
        if let Err(error) = self
            .retire_locked_until(page, state, Some(Instant::now()))
            .await
        {
            tracing::warn!(target: "kxed::livecell", page = %page, error = %error, "livecell component drop failed after info");
        }
    }

    fn record_info_timeout(&self, page: &str, topic: &str) {
        let counters = &self.inner.counters;
        counters.command_timeouts.fetch_add(1, Ordering::Relaxed);
        if let Some(suppressed) = counters.timeout_warnings.admit() {
            tracing::warn!(target: "kxed::livecell", page = %page, topic = %topic, timeout_ms = self.inner.config.command_timeout.as_millis() as u64, suppressed, "livecell info exceeded its deadline");
        }
    }

    /// 用户可见类别是业务结论，只记 debug；依赖故障与内部错误按窗口合并成 warn。
    fn warn_info_failure(&self, page: &str, (topic, name): (&str, &str), error: &LiveError) {
        if error.kind().is_public() {
            tracing::debug!(target: "kxed::livecell", page = %page, topic = %topic, name = %name, code = error.code(), "livecell component rejected a topic message");
            return;
        }
        if let Some(suppressed) = self.inner.counters.component_warnings.admit() {
            tracing::warn!(target: "kxed::livecell", page = %page, topic = %topic, name = %name, error = %error, suppressed, "livecell component failed to handle a topic message");
        }
    }
}
