use super::failure::{
    add_field_error, field_limit_error, runtime_command_error, WrittenFieldFailure,
};
use super::{remember_processed, write_fields, Handled};
use crate::runtime::navigation::{navigation_response, NavigationPayload};
use crate::runtime::{FrameSink, LivecellRuntime, PageState, RuntimeError};
use crate::{
    CommandError, ComponentEvent, ComponentOperation, DecodedMessage, Effect, EventCtx,
    ServerMessage, Viewer, PROTOCOL_VERSION,
};

impl LivecellRuntime {
    pub(super) async fn handle_event(
        &self,
        message: DecodedMessage,
        state: &mut PageState,
        viewer: &Viewer,
        deadline: tokio::time::Instant,
        frames: Option<FrameSink>,
    ) -> Result<Handled, RuntimeError> {
        if super::notification::is_notification_command(&message) {
            return self.handle_notification(message, state).await;
        }
        let mut ctx = EventCtx::new(viewer)
            .with_language(self.inner.language(state.locale.clone()))
            .with_runner(self.procedure_runner())
            .with_frames(frames);
        let mut operations = Vec::with_capacity(message.updates.len() + message.calls.len());
        for update in &message.updates {
            operations.push(ComponentEvent {
                target: update.path.clone(),
                payload: serde_json::json!({"value": update.value}),
                operation: ComponentOperation::Update {
                    value: update.value.clone(),
                },
            });
        }
        for call in &message.calls {
            let payload = match call.params.as_slice() {
                [] => serde_json::json!({}),
                [payload] if call.metadata.is_null() || call.metadata == serde_json::json!({}) => {
                    payload.clone()
                }
                _ => serde_json::json!({"params": call.params, "metadata": call.metadata}),
            };
            operations.push(ComponentEvent {
                target: call.method.clone(),
                payload,
                operation: ComponentOperation::Call {
                    params: call.params.clone(),
                    metadata: call.metadata.clone(),
                },
            });
        }
        let event_started = std::time::Instant::now();
        let operation_count = operations.len();
        let calls = crate::runtime::trace::capture_call_names(&message.calls, |c| &c.method);
        let updates = message.updates.len();
        let mut returns = Vec::new();
        let mut error = None;
        let mut delivered = Vec::new();
        let limit = self.inner.config.max_field_store_bytes;
        for (operation_index, mut event) in operations.into_iter().enumerate() {
            let is_call = matches!(&event.operation, ComponentOperation::Call { .. });
            let target = event.target.clone();
            // 超限写入在落地前就被拒；不能把它交给组件，否则同一条消息里的后续 operation 会基于一个客户端以为已写入的 store 继续跑。
            let applied = match super::field_writes::apply_operation(state, &mut event, limit) {
                Ok(applied) => applied,
                Err(limit) => {
                    error = Some(field_limit_error(limit, operation_index));
                    break;
                }
            };
            let apply = applied.apply;
            // Dropped 的写入依赖的组件条目已不匹配，store 未变，交给组件等于让它处理一条没有落地的更新。
            if matches!(
                apply,
                crate::store::FieldApply::Consumed | crate::store::FieldApply::Dropped
            ) {
                if is_call {
                    returns.push(serde_json::Value::Null);
                }
                continue;
            }
            ctx.set_fields(Some((state.field_store.clone(), state.collections.clone())));
            ctx.set_previous_field(applied.previous);
            delivered.extend(applied.delivered);
            let outcome = crate::live::within(
                self.procedure_runner(),
                viewer,
                state.component.event(event, &mut ctx),
            )
            .await;
            // 组件返回后立即交还引用，下一次写入的 make_mut 才不必整份复制 store。
            ctx.set_fields(None);
            ctx.set_previous_field(None);
            let writes = ctx.take_field_writes();
            #[cfg(feature = "fly")]
            if let (Some(preserved), true) = (ctx.take_discard_form_values(), outcome.is_ok()) {
                let store = std::sync::Arc::make_mut(&mut state.field_store);
                if let Some(fields) = store.as_object_mut() {
                    fields.retain(|path, _| path.starts_with('$') || preserved.contains(path));
                    state.store_bytes = crate::store::json_len(store);
                    state.resync_fields |= updates > 0;
                }
            }
            match outcome {
                Ok(()) => {
                    if let Err(limit) = write_fields(state, writes, &delivered, limit) {
                        error = Some(field_limit_error(limit, operation_index));
                        break;
                    }
                }
                Err(failure) if apply == crate::store::FieldApply::Written => {
                    if !add_field_error(&mut ctx, &failure) && state.written_failure.is_none() {
                        state.written_failure = Some(WrittenFieldFailure {
                            operation: operation_index,
                            target,
                            error: failure,
                        });
                    }
                    let _ = ctx.take_return_value();
                }
                Err(failure) => {
                    let _ = ctx.take_return_value();
                    add_field_error(&mut ctx, &failure);
                    error = Some(CommandError::component(&failure, operation_index, target));
                    break;
                }
            }
            if is_call {
                returns.push(ctx.take_return_value().unwrap_or(serde_json::Value::Null));
            } else {
                let _ = ctx.take_return_value();
            }
        }
        // 组件可能在返回 Err 前已经改变状态，失败也必须消费 revision 并返回当前真实状态。
        state.revision = state.revision.saturating_add(1);
        use crate::runtime::trace;
        let rev = state.revision;
        let failed = error.is_some();
        trace::record_event(&calls, updates, operation_count, rev, event_started, failed);
        let mut output = ctx.into_output();
        self.start_once(&message.page, state, std::mem::take(&mut output.streams));
        self.reconcile_streams(&message.page, state);
        let mut effects = std::mem::take(&mut output.effects);
        let drafts = std::mem::take(&mut output.notifications);
        if error.is_none()
            && output.validation_errors.is_empty()
            && !effects
                .iter()
                .any(|effect| matches!(effect, Effect::Validation { .. }))
        {
            if let Some(navigation) = output.navigation {
                let old_page = message.page.clone();
                let session = state.session.clone();
                let page_viewer = state.viewer.clone();
                #[cfg(feature = "fly")]
                let page_viewer = page_viewer.with_result_from(viewer);
                match self
                    .mount_navigation(
                        &navigation.url,
                        page_viewer.clone(),
                        state.locale.clone(),
                        &session,
                        &old_page,
                        deadline,
                    )
                    .await
                {
                    Ok(None) => {
                        let url = navigation.url.clone();
                        #[cfg(feature = "fly")]
                        let url = viewer.result_redirect(url);
                        effects.push(Effect::Redirect { url });
                    }
                    Ok(Some(mounted)) => {
                        let mut view_assets = crate::AssetCollector::new();
                        view_assets.extend_assets(&output.view_assets);
                        view_assets.extend_assets(&output.retained_view_assets);
                        let payload = NavigationPayload {
                            returns: returns.clone(),
                            dispatches: output.dispatches.clone(),
                            effects: effects.clone(),
                            assets: output.assets.clone(),
                            view_assets: view_assets.finish(),
                            error: error.clone(),
                        };
                        let notification_effect = self.inner.finalize_navigation_notifications(
                            &session,
                            &old_page,
                            &mounted.page,
                            &mounted.locale,
                            drafts.clone(),
                            |effect| {
                                let response = navigation_response(
                                    &old_page,
                                    &message.event_id,
                                    &navigation.url,
                                    &mounted,
                                    &payload,
                                    effect,
                                );
                                self.inner.check_navigation_response(&response)
                            },
                        );
                        match notification_effect {
                            Ok(notification_effect) => {
                                let response = navigation_response(
                                    &old_page,
                                    &message.event_id,
                                    &navigation.url,
                                    &mounted,
                                    &payload,
                                    &notification_effect,
                                );
                                self.inner
                                    .assets
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .extend(&output.assets);
                                let response = self
                                    .complete_navigation(
                                        &old_page,
                                        state,
                                        response,
                                        operation_count,
                                        deadline,
                                    )
                                    .await?;
                                return Ok(self
                                    .remember_retired(message, page_viewer, response)
                                    .into());
                            }
                            Err(finalization_error) => {
                                let _ = self.drop_page(&mounted.page).await;
                                error = Some(runtime_command_error(
                                    finalization_error,
                                    operation_count,
                                    error,
                                ));
                            }
                        }
                    }
                    Err(navigation_error) => {
                        error = Some(runtime_command_error(
                            navigation_error,
                            operation_count,
                            error,
                        ));
                    }
                }
            }
        }
        let mut assets = crate::Assets::default()
            .styles(state.component.styles())
            .scripts(state.component.scripts());
        let mut view_assets = crate::AssetCollector::new();
        match self
            .inner
            .record_notifications(&state.session, &message.page, drafts)
        {
            Ok(Some(notification)) => {
                assets.extend(&notification.assets);
                view_assets.extend_assets(&notification.view_assets);
                effects.push(notification.effect);
            }
            Ok(None) => {}
            Err(finalization_error) => {
                error = Some(runtime_command_error(
                    finalization_error,
                    operation_count,
                    error,
                ));
            }
        }
        let force_full_render = error.is_some()
            || !output.validation_errors.is_empty()
            || effects
                .iter()
                .any(|effect| matches!(effect, Effect::Validation { .. }));
        if force_full_render {
            effects.retain(|effect| {
                !matches!(
                    effect,
                    Effect::Morph { target, .. } | Effect::Patch { target, .. }
                        if target != "livecell-notifications"
                )
            });
        } else {
            assets.extend(&output.assets);
            view_assets.extend_assets(&output.view_assets);
        }
        assets.extend(&output.retained_assets);
        view_assets.extend_assets(&output.retained_view_assets);
        let render = force_full_render || output.render_page;
        state.resync_fields |= !render && !delivered.is_empty();
        // 带错误的回执里浏览器保留自己的值，改写要由下一次不带错误的渲染再同步。
        let resync_again = force_full_render && state.resync_fields;
        if render {
            let page_effect = self.render_event_page_effect(
                &message.page,
                state,
                viewer,
                &output.validation_errors,
                &assets,
                &mut view_assets,
            );
            effects.insert(0, page_effect);
            state.resync_fields = resync_again;
        } else if effects.iter().any(|effect| {
            matches!(
                effect,
                Effect::Morph { target, .. } | Effect::Patch { target, .. }
                    if target == &message.page
            )
        }) {
            state.advance_render_epoch();
            state.invalidate_snapshot_baseline();
        }
        effects.splice(0..0, output.appended);
        let asset_descriptors =
            crate::runtime::delivery::merged_descriptors(&assets, &[&view_assets.finish()]);
        let response = self.inner.finalize_command_response(
            ServerMessage {
                version: PROTOCOL_VERSION,
                page: message.page.clone(),
                connection: None,
                csrf: None,
                event_id: Some(message.event_id.clone()),
                revision: state.revision,
                returns,
                dispatches: output.dispatches,
                error,
                assets: asset_descriptors.clone(),
                effects,
            },
            operation_count,
        )?;
        if !response.0.assets.is_empty() && response.0.assets == asset_descriptors {
            self.inner
                .assets
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .extend(&assets);
        }
        let config = &self.inner.config;
        Ok(remember_processed(state, message, response, config))
    }
}
