use super::remember_processed;
use crate::runtime::navigation::{navigation_response, NavigationPayload};
use crate::runtime::*;
use crate::{
    ClientMessage, CommandError, ComponentEvent, ComponentOperation, Effect, EventContext,
    PROTOCOL_VERSION,
};

impl LivecellRuntime {
    pub(super) async fn handle_event(
        &self,
        message: ClientMessage,
        mut state: tokio::sync::MutexGuard<'_, PageState>,
        viewer: &Viewer,
    ) -> Result<ServerMessage, RuntimeError> {
        if is_notification_command(&message) {
            return self.handle_notification(message, state).await;
        }
        let mut context = EventContext::new(viewer);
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
        for (operation_index, event) in operations.into_iter().enumerate() {
            let is_call = matches!(&event.operation, ComponentOperation::Call { .. });
            let target = event.target.clone();
            let apply = crate::store::apply_field_operation(&mut state.field_store, &event);
            // 超限 field path 在写入前就被拒；不能把它交给组件，否则同一条消息里的
            // 后续 operation 会基于一个客户端以为已写入的 store 继续跑。
            if apply == crate::store::FieldApply::Rejected {
                error = Some(CommandError::resource_limit(
                    "field path",
                    crate::MAX_FIELD_INDEX,
                    operation_index,
                ));
                break;
            }
            if apply == crate::store::FieldApply::Consumed {
                if is_call {
                    returns.push(serde_json::Value::Null);
                }
                continue;
            }
            match state.component.event(event, &mut context).await {
                Ok(()) => {}
                Err(_) if apply == crate::store::FieldApply::Written => {
                    let _ = context.take_return_value();
                }
                Err(message) => {
                    let _ = context.take_return_value();
                    error = Some(CommandError::component(message, operation_index, target));
                    break;
                }
            }
            if is_call {
                returns.push(
                    context
                        .take_return_value()
                        .unwrap_or(serde_json::Value::Null),
                );
            } else {
                let _ = context.take_return_value();
            }
        }
        // 组件可能在返回 Err 前已经改变状态，失败也必须消费 revision 并返回当前真实状态。
        state.revision = state.revision.saturating_add(1);
        let mut output = context.into_output();
        let mut effects = std::mem::take(&mut output.effects);
        let notifications = Some(std::mem::take(&mut output.notifications));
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
                    .mount_navigation(&navigation.url, page_viewer.clone(), &session, &old_page)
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
                            notifications.as_ref().expect("event notifications").clone(),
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
                                    .expect("Livecell asset registry")
                                    .extend(&output.assets);
                                drop(state);
                                let response = self
                                    .complete_navigation(old_page, response, operation_count)
                                    .await?;
                                self.remember_retired(message, page_viewer, response.clone());
                                return Ok(response);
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
        if let Some(notifications) = notifications {
            if let Err(finalization_error) = self.inner.record_notifications(
                &state.session,
                &message.page,
                notifications,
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
        if force_full_render {
            effects.retain(|effect| {
                !matches!(effect, Effect::Morph { target, .. } if target != "livecell-notifications")
            });
        } else {
            assets.extend(&output.assets);
        }
        if force_full_render || output.render_page {
            let mut known_sensitive = std::mem::take(&mut state.sensitive);
            let rendered = render_page(
                state.component.as_ref(),
                RenderContext::with_validation(
                    &message.page,
                    state.revision,
                    &output.validation_errors,
                ),
                viewer,
                crate::RenderOperation::Event,
                &state.field_store,
                crate::runtime::page_render::Snapshot {
                    restore: self.inner.recovery_enabled(),
                    max_store_bytes: self.inner.max_store_bytes(),
                    known_sensitive: &mut known_sensitive,
                },
            );
            state.sensitive = known_sensitive;
            assets.extend(rendered.assets());
            effects.insert(
                0,
                Effect::Morph {
                    target: message.page.clone(),
                    html: rendered.into_string(),
                },
            );
        }
        let asset_descriptors = assets.descriptors();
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
        if !response.assets.is_empty() && response.assets == asset_descriptors {
            self.inner
                .assets
                .lock()
                .expect("Livecell asset registry")
                .extend(&assets);
        }
        remember_processed(
            &mut state,
            message.clone(),
            response.clone(),
            self.inner.config.max_dedup_events,
        );
        self.remember_retired(message, viewer.clone(), response.clone());
        Ok(response)
    }

    async fn handle_notification(
        &self,
        message: ClientMessage,
        mut state: tokio::sync::MutexGuard<'_, PageState>,
    ) -> Result<ServerMessage, RuntimeError> {
        let id = message
            .calls
            .first()
            .and_then(|call| call.params.first())
            .and_then(|payload| payload.get("id"))
            .and_then(serde_json::Value::as_str)
            .ok_or(RuntimeError::InvalidNotification)?;
        let delivery = self.notification_action_delivery(
            &state.session,
            &message.page,
            id,
            message.calls[0].method == "$notifications.close",
        )?;
        state.revision = state.revision.saturating_add(1);
        let response = self.inner.finalize_command_response(
            ServerMessage {
                version: PROTOCOL_VERSION,
                page: message.page.clone(),
                connection: None,
                csrf: None,
                event_id: Some(message.event_id.clone()),
                revision: state.revision,
                returns: vec![serde_json::Value::Null],
                dispatches: Vec::new(),
                error: None,
                assets: delivery.assets.descriptors(),
                effects: vec![delivery.effect],
            },
            1,
        )?;
        remember_processed(
            &mut state,
            message.clone(),
            response.clone(),
            self.inner.config.max_dedup_events,
        );
        self.remember_retired(message, state.viewer.clone(), response.clone());
        Ok(response)
    }
}

fn is_notification_command(message: &ClientMessage) -> bool {
    message.kind == ClientKind::Event
        && message.updates.is_empty()
        && message.calls.len() == 1
        && matches!(
            message.calls[0].method.as_str(),
            "$notifications.read" | "$notifications.close"
        )
}

fn runtime_command_error(
    runtime_error: RuntimeError,
    operation_count: usize,
    prior: Option<CommandError>,
) -> CommandError {
    match runtime_error {
        RuntimeError::ResourceLimit { resource, limit }
        | RuntimeError::Navigation(MountError::ResourceLimit { resource, limit }) => {
            CommandError::resource_limit(resource, limit, operation_count)
        }
        error => CommandError::finalization(error.to_string(), operation_count, prior),
    }
}
