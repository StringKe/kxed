use super::failure::{
    add_field_error, field_limit_error, runtime_command_error, WrittenFieldFailure,
};
use super::{remember_processed, write_fields, Handled};
use crate::runtime::navigation::{navigation_response, NavigationPayload};
use crate::runtime::{render_page, FrameSink, LivecellRuntime, PageState, RuntimeError};
use crate::{
    CommandError, ComponentEvent, ComponentOperation, DecodedMessage, Effect, EventCtx, RenderCtx,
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
        let operation_count = operations.len();
        let mut returns = Vec::new();
        let mut error = None;
        for (operation_index, mut event) in operations.into_iter().enumerate() {
            let is_call = matches!(&event.operation, ComponentOperation::Call { .. });
            let target = event.target.clone();
            let apply = {
                let page = &mut *state;
                let component = &page.component;
                let load = || component.schema_state();
                let base =
                    crate::store::CollectionBase::lazy(&load).with_collections(&page.collections);
                crate::store::apply_field_operation_capped(
                    std::sync::Arc::make_mut(&mut page.field_store),
                    &mut page.store_bytes,
                    self.inner.config.max_field_store_bytes,
                    &mut event,
                    &base,
                )
            };
            // 超限写入在落地前就被拒；不能把它交给组件，否则同一条消息里的后续 operation 会基于一个客户端以为已写入的 store 继续跑。
            let apply = match apply {
                Ok(apply) => apply,
                Err(limit) => {
                    error = Some(field_limit_error(limit, operation_index));
                    break;
                }
            };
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
            let outcome = crate::live::within(
                self.procedure_runner(),
                viewer,
                state.component.event(event, &mut ctx),
            )
            .await;
            // 组件返回后立即交还引用，下一次写入的 make_mut 才不必整份复制 store。
            ctx.set_fields(None);
            let writes = ctx.take_field_writes();
            #[cfg(feature = "fly")]
            if let (Some(preserved), true) = (ctx.take_discard_form_values(), outcome.is_ok()) {
                let store = std::sync::Arc::make_mut(&mut state.field_store);
                if let Some(fields) = store.as_object_mut() {
                    fields.retain(|path, _| path.starts_with('$') || preserved.contains(path));
                    state.store_bytes = crate::store::json_len(store);
                }
            }
            match outcome {
                Ok(()) => {
                    let limit = self.inner.config.max_field_store_bytes;
                    if let Err(limit) = write_fields(state, writes, limit) {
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
        let mut output = ctx.into_output();
        self.start_once(&message.page, state, std::mem::take(&mut output.streams));
        self.reconcile_streams(&message.page, state);
        let mut effects = std::mem::take(&mut output.effects);
        let drafts = Some(std::mem::take(&mut output.notifications));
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
                    Ok(None) => effects.push(Effect::Redirect {
                        url: navigation.url.clone(),
                    }),
                    Ok(Some(mounted)) => {
                        let payload = NavigationPayload {
                            returns: returns.clone(),
                            dispatches: output.dispatches.clone(),
                            effects: effects.clone(),
                            assets: output.assets.clone(),
                            error: error.clone(),
                        };
                        let notification_effect = self.inner.finalize_navigation_notifications(
                            &session,
                            &old_page,
                            &mounted.page,
                            &mounted.locale,
                            drafts.as_ref().expect("event notification drafts").clone(),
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
        if let Some(drafts) = drafts {
            if let Err(finalization_error) = self.inner.record_notifications(
                &state.session,
                &message.page,
                drafts,
                &mut effects,
                &mut assets,
            ) {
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
        let mut view_assets = crate::AssetCollector::new();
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
        if force_full_render || output.render_page {
            let mut known_sensitive = std::mem::take(&mut state.sensitive);
            let mut collections = Default::default();
            let language = self.inner.language(state.locale.clone());
            let rendered = render_page(
                &state.component,
                &mut state.reactive,
                RenderCtx::with_validation(
                    &message.page,
                    state.revision,
                    &output.validation_errors,
                ),
                viewer,
                crate::RenderOperation::Event,
                &state.field_store,
                crate::runtime::page_render::Snapshot {
                    restore: self.inner.is_recovery_enabled(),
                    max_store_bytes: self.inner.max_store_bytes(),
                    known_sensitive: &mut known_sensitive,
                    collections: &mut collections,
                    language: &language,
                },
            );
            state.sensitive = known_sensitive;
            if !collections.is_empty() || !state.collections.is_empty() {
                state.collections = std::sync::Arc::new(collections);
            }
            view_assets.extend_assets(&rendered.view_assets);
            let page_effect = if let Some(next_snap) = rendered.snapshot {
                state.block_arena.begin_frame();
                let idx = state.block_arena.push_current(next_snap);
                if let (Some(prev), Some(curr)) = (
                    state.block_arena.previous(idx),
                    state.block_arena.current(idx),
                ) {
                    let ops = crate::diff_blocks(prev, curr, &mut state.diff_scratch);
                    let base_seq = state.patch_seq;
                    let next_seq = base_seq.wrapping_add(1);
                    state.patch_seq = next_seq;
                    let frame = crate::JsonPatchFrame {
                        base_seq,
                        next_seq,
                        templates: Vec::new(),
                        ops,
                    };
                    state.patch_history.push(frame.clone());
                    state.last_html = Some(rendered.html);
                    Effect::Patch {
                        target: message.page.clone(),
                        frame,
                    }
                } else {
                    state.patch_history.reset_evicted(state.patch_seq);
                    state.last_html = Some(rendered.html.clone());
                    Effect::Morph {
                        target: message.page.clone(),
                        html: rendered.html,
                    }
                }
            } else if let Some(ops) = state
                .last_html
                .as_deref()
                .and_then(|prev| crate::runtime::page_render::diff_text_slots(prev, &rendered.html))
            {
                let base_seq = state.patch_seq;
                let next_seq = base_seq.wrapping_add(1);
                state.patch_seq = next_seq;
                let frame = crate::JsonPatchFrame {
                    base_seq,
                    next_seq,
                    templates: Vec::new(),
                    ops,
                };
                state.patch_history.push(frame.clone());
                state.last_html = Some(rendered.html);
                Effect::Patch {
                    target: message.page.clone(),
                    frame,
                }
            } else {
                state.patch_history.reset_evicted(state.patch_seq);
                state.last_html = Some(rendered.html.clone());
                Effect::Morph {
                    target: message.page.clone(),
                    html: rendered.html,
                }
            };
            effects.insert(0, page_effect);
        }
        effects.splice(0..0, output.appended);
        let mut asset_descriptors = assets.descriptors();
        asset_descriptors.extend(crate::asset::view_assets_to_descriptors(
            &view_assets.finish(),
        ));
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
