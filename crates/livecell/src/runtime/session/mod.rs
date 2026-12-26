mod expiry;
mod lease;
mod push;
mod registry;
mod replay;
mod state;
mod table;

use super::{LivecellRuntime, RuntimeError, connect_remount_signal};
use crate::{ClientKind, ClientMessage, PROTOCOL_VERSION, ServerMessage, Viewer};
pub(super) use push::PushChannel;
pub use push::SessionPush;
pub use replay::PushReplay;
pub use state::{ConnectOutcome, ConnectedPage};
pub(super) use state::{NotificationLane, SessionNotification, SessionState};
use std::sync::Arc;
use std::time::Instant;
pub(super) use table::SessionTable;

impl Default for LivecellRuntime {
    fn default() -> Self {
        Self::from_validated_config(super::LivecellLimits::default())
    }
}

impl super::RuntimeInner {
    /// session token 与 page token 携带同一个归址 tag，因此同样经注入的 addressing 铸造；Unavailable 阻止创建无法被集群归址的 session。
    pub(super) fn mint_session_token(&self) -> Result<String, RuntimeError> {
        self.mint_token().map_err(|error| match error {
            crate::address::AddressError::Entropy => RuntimeError::Entropy,
            crate::address::AddressError::Unavailable => RuntimeError::Addressing,
        })
    }
}

impl LivecellRuntime {
    /// 本进程是否真的持有该 session。session token 的 tag 是客户端可读可伪造的，宿主在转发入口据此拒绝「由客户端指定承载节点」的请求。
    pub fn has_session(&self, session: &str) -> bool {
        self.inner
            .sessions
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(session)
    }

    pub async fn connect(
        &self,
        message: ClientMessage,
        viewer: &Viewer,
    ) -> Result<ConnectOutcome, RuntimeError> {
        message
            .validate_with_limits(
                self.inner.config.max_request_bytes,
                self.inner.config.max_operations_per_message,
            )
            .map_err(|_| RuntimeError::InvalidMessage)?;
        self.expire_page_if_stale(&message.page);
        if message.kind != ClientKind::Connect {
            return Err(RuntimeError::ConnectRequired);
        }
        let page = self
            .inner
            .pages
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&message.page)
            .cloned();
        // 与命令同样先比对不可变凭据再限期等页锁；connect 不占每 page 的排队名额。
        let topics = self
            .inner
            .topics
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .topics_of(&message.page);
        let page_state = match &page {
            Some(page) => {
                page.authorize(&message.connection, &message.csrf, viewer)?;
                let state = self.lock_bounded(page, &message.page).await?;
                Some(state).filter(|state| !state.retired)
            }
            None => None,
        };
        let Some(mut page_state) = page_state else {
            // recovery 关闭时死 page 返回 PageNotFound，不产生 Remount 帧；开启时死 page 转成一条可回显的 Remount 帧，浏览器带表单态原地重挂。
            if self.inner.is_recovery_enabled() {
                let signal = connect_remount_signal(&message);
                self.inner.check_response(&signal)?;
                return Ok(ConnectOutcome::Remount(signal));
            }
            return Err(RuntimeError::PageNotFound);
        };
        // 页锁外鉴权的是索引里的 topic，与页内保存的不一致说明索引已失效，按拒绝处理。
        if page_state.topics != topics {
            return Err(RuntimeError::Unauthorized);
        }
        // 凭据相符而 revision 分叉不是越权：浏览器据此重挂成与服务端一致的新 page。
        if page_state.revision != message.revision {
            return Err(RuntimeError::Revision {
                expected: page_state.revision,
                actual: message.revision,
            });
        }
        // WS 握手/重连/rebind 每次按握手帧显式刷新能力标记，未声明一律按不支持处理。
        page_state.supports_region_patch = crate::is_region_patch_requested(&message);
        // 首屏之后、本页还没有推送接收方时完成的 mount 期加载：整页渲染随 connect 回执补发。
        let loaded = if page_state.loads.is_unsent() {
            Some(
                self.render_published(&message.page, &mut page_state)
                    .await?,
            )
        } else {
            None
        };
        // 断线重连基线同步：未带序号或未跨过 Morph 屏障时补发完整对齐，否则按历史环补发或回退 `FullSync`。
        let mut patch_replays = Vec::new();
        let mut assets = Vec::new();
        if loaded.is_none() {
            match message.last_applied_seq {
                None => {
                    if page_state.patch_seq != 0 || page_state.last_morph_patch_seq.is_some() {
                        patch_replays.push(
                            self.render_published(&message.page, &mut page_state)
                                .await?,
                        );
                    }
                }
                Some(client_seq) => {
                    let behind_morph = page_state
                        .last_morph_patch_seq
                        .is_some_and(|morph_seq| client_seq <= morph_seq);
                    if behind_morph && client_seq == page_state.patch_seq {
                        patch_replays.push(
                            self.render_published(&message.page, &mut page_state)
                                .await?,
                        );
                    } else if behind_morph || client_seq != page_state.patch_seq {
                        let replayed = (!behind_morph)
                            .then(|| {
                                page_state
                                    .patch_history
                                    .replay_since(client_seq, page_state.patch_seq)
                            })
                            .flatten();
                        match replayed {
                            Some((frames, replay_assets)) => {
                                assets = replay_assets;
                                for frame in frames {
                                    patch_replays.push(crate::EffectDelivery::patch(
                                        message.page.clone(),
                                        frame,
                                    ));
                                }
                            }
                            None => {
                                let (html, assets, view_assets) = self
                                    .render_published_html(&message.page, &mut page_state)
                                    .await?;
                                let frame = crate::JsonPatchFrame {
                                    base_seq: client_seq,
                                    next_seq: page_state.patch_seq,
                                    templates: Vec::new(),
                                    ops: vec![crate::PatchOp::FullSync { html }],
                                };
                                patch_replays.push(crate::EffectDelivery {
                                    effect: crate::Effect::Patch {
                                        target: message.page.clone(),
                                        frame,
                                    },
                                    assets,
                                    view_assets,
                                });
                            }
                        }
                    }
                }
            }
        }
        let (lane, channel) = self.inner.session_lane(&page_state.session)?;
        let (mailbox, receiver) = {
            let committed = lane.lock().unwrap_or_else(|e| e.into_inner());
            (Arc::clone(&committed), channel.sender.subscribe())
        };
        let notification = if mailbox
            .iter()
            .all(|notification| !notification.visible_pages.contains(&message.page))
        {
            None
        } else {
            Some(self.inner.notification_effect_from(
                &mailbox,
                &message.page,
                &page_state.locale,
            )?)
        };
        let deliveries: Vec<_> = loaded
            .into_iter()
            .chain(patch_replays)
            .chain(notification)
            .collect();
        let mut effects = Vec::with_capacity(deliveries.len());
        for delivery in &deliveries {
            effects.push(delivery.effect.clone());
            assets.extend(self.inner.check_delivery(delivery)?);
        }
        if deliveries.len() > 1 {
            super::delivery::normalize_descriptors(&mut assets);
        }
        let response = ServerMessage {
            version: PROTOCOL_VERSION,
            page: message.page.clone(),
            connection: None,
            csrf: None,
            event_id: Some(message.event_id),
            revision: page_state.revision,
            returns: Vec::new(),
            dispatches: Vec::new(),
            error: None,
            assets,
            effects,
        };
        self.inner.check_response(&response)?;
        let mut sessions = self
            .inner
            .sessions
            .write()
            .unwrap_or_else(|e| e.into_inner());
        let lease = sessions
            .get_mut(&page_state.session)
            .ok_or(RuntimeError::SessionNotFound)?
            .pages
            .get_mut(&message.page)
            .ok_or(RuntimeError::PageNotFound)?;
        for delivery in &deliveries {
            self.inner.register_delivery(delivery);
        }
        let now = Instant::now();
        lease.touch_page(now);
        lease.touch_connection(now);
        lease.active_connections = lease.active_connections.saturating_add(1);
        page_state.loads.mark_sent();
        Ok(ConnectOutcome::Attached(ConnectedPage {
            page: message.page.clone(),
            session: page_state.session.clone(),
            response,
            receiver,
        }))
    }

    /// 刷新活跃连接的可达时刻。宿主在本地 WS 每帧与远端 keepalive 上调用；长时间无帧的连接到期后，`active_connections` 不无条件保活 page。
    pub fn touch_connection(&self, session: &str, page: &str) -> Result<(), RuntimeError> {
        let sessions = self
            .inner
            .sessions
            .read()
            .unwrap_or_else(|e| e.into_inner());
        let lease = sessions
            .get(session)
            .ok_or(RuntimeError::SessionNotFound)?
            .pages
            .get(page)
            .ok_or(RuntimeError::PageNotFound)?;
        lease.touch_connection(Instant::now());
        Ok(())
    }

    /// 查询本 session 推送回放环中 `seq > last_seq` 且作用于 `page` 的事件，供 SSE `Last-Event-ID` 断线补发。
    pub fn replay_pushes(
        &self,
        session: &str,
        page: &str,
        last_seq: u64,
    ) -> Result<PushReplay, RuntimeError> {
        let sessions = self
            .inner
            .sessions
            .read()
            .unwrap_or_else(|e| e.into_inner());
        let state = sessions.get(session).ok_or(RuntimeError::SessionNotFound)?;
        if !state.pages.contains_key(page) {
            return Err(RuntimeError::PageNotFound);
        }
        Ok(state.channel.replay_since(last_seq, page))
    }

    /// 返回本 session 当前最新推送序号（尚未产生推送时为 0）。
    pub fn current_push_seq(&self, session: &str) -> Result<u64, RuntimeError> {
        let sessions = self
            .inner
            .sessions
            .read()
            .unwrap_or_else(|e| e.into_inner());
        let state = sessions.get(session).ok_or(RuntimeError::SessionNotFound)?;
        Ok(state.channel.latest_seq())
    }

    pub fn disconnect(&self, session: &str, page: &str) {
        if let Some(state) = self
            .inner
            .sessions
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(session)
            && let Some(lease) = state.pages.get_mut(page)
        {
            lease.active_connections = lease.active_connections.saturating_sub(1);
            lease.touch_last_seen(Instant::now());
        }
    }

    pub fn transfer_connection(
        &self,
        session: &str,
        old_page: &str,
        new_page: &str,
    ) -> Result<(), RuntimeError> {
        if old_page == new_page {
            return Ok(());
        }
        let mut sessions = self
            .inner
            .sessions
            .write()
            .unwrap_or_else(|e| e.into_inner());
        let state = sessions
            .get_mut(session)
            .ok_or(RuntimeError::SessionNotFound)?;
        let now = Instant::now();
        if let Some(old) = state.pages.get_mut(old_page) {
            old.active_connections = old.active_connections.saturating_sub(1);
            old.touch_last_seen(now);
        }
        let new = state
            .pages
            .get_mut(new_page)
            .ok_or(RuntimeError::PageNotFound)?;
        new.active_connections = new.active_connections.saturating_add(1);
        new.touch_page(now);
        new.touch_connection(now);
        Ok(())
    }
}
