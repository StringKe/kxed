use super::*;

#[tokio::test]
async fn custom_backend_without_atomic_batch_rejects_notify_many_before_writing() {
    struct RejectingMemoryStore {
        inner: MemoryNotifyStore,
        reject_id: String,
    }

    impl NotifyStoreBackend for RejectingMemoryStore {
        fn insert_notification_batch(
            &self,
            batch: NewNotification,
        ) -> NotifyStoreFuture<'_, Result<(), NotifyError>> {
            if batch.recipient
                == Recipient::user_of(GuardName::new("user").unwrap(), &self.reject_id)
            {
                return Box::pin(std::future::ready(Err(NotifyError::Storage(
                    "simulated recipient failure".into(),
                ))));
            }
            self.inner.insert_notification_batch(batch)
        }

        fn page_notifications<'a>(
            &'a self,
            of: &'a Recipient,
            unread_only: bool,
            before: Option<&'a str>,
            limit: u64,
        ) -> NotifyStoreFuture<'a, Result<Vec<DatabaseNotification>, NotifyError>> {
            self.inner
                .page_notifications(of, unread_only, before, limit)
        }

        fn unread_count<'a>(
            &'a self,
            of: &'a Recipient,
        ) -> NotifyStoreFuture<'a, Result<u64, NotifyError>> {
            self.inner.unread_count(of)
        }

        fn mark_read<'a>(
            &'a self,
            of: &'a Recipient,
            id: Option<&'a str>,
            now_ms: i64,
        ) -> NotifyStoreFuture<'a, Result<u64, NotifyError>> {
            self.inner.mark_read(of, id, now_ms)
        }

        fn delete_notification<'a>(
            &'a self,
            of: &'a Recipient,
            id: &'a str,
        ) -> NotifyStoreFuture<'a, Result<u64, NotifyError>> {
            self.inner.delete_notification(of, id)
        }

        fn claim_outbox<'a>(
            &'a self,
            token: &'a str,
            now_ms: i64,
            lease_until_ms: i64,
            limit: u32,
        ) -> NotifyStoreFuture<'a, Result<Vec<OutboxDelivery>, NotifyError>> {
            self.inner
                .claim_outbox(token, now_ms, lease_until_ms, limit)
        }

        fn delete_claimed_outbox<'a>(
            &'a self,
            token: &'a str,
            ids: &'a [i64],
        ) -> NotifyStoreFuture<'a, Result<u64, NotifyError>> {
            self.inner.delete_claimed_outbox(token, ids)
        }

        fn release_claimed_outbox<'a>(
            &'a self,
            token: &'a str,
            ids: &'a [i64],
            retry_at_ms: i64,
            error: &'a str,
            refund: bool,
        ) -> NotifyStoreFuture<'a, Result<(), NotifyError>> {
            self.inner
                .release_claimed_outbox(token, ids, retry_at_ms, error, refund)
        }

        fn surrender_outbox<'a>(
            &'a self,
            tokens: &'a [String],
            now_ms: i64,
        ) -> NotifyStoreFuture<'a, Result<(), NotifyError>> {
            self.inner.surrender_outbox(tokens, now_ms)
        }

        fn move_claimed_to_dead_letter<'a>(
            &'a self,
            token: &'a str,
            dead: &'a [(OutboxDelivery, String)],
        ) -> NotifyStoreFuture<'a, Result<u64, NotifyError>> {
            self.inner.move_claimed_to_dead_letter(token, dead)
        }

        fn list_dead_letters<'a>(
            &'a self,
            channel: Option<&'a str>,
            after: Option<u64>,
            limit: u64,
        ) -> NotifyStoreFuture<'a, Result<Vec<DeadLetter>, NotifyError>> {
            self.inner.list_dead_letters(channel, after, limit)
        }

        fn replay_dead_letters<'a>(
            &'a self,
            channel: Option<&'a str>,
            after: Option<u64>,
            max_rows: u64,
        ) -> NotifyStoreFuture<'a, DeadLetterReplay> {
            self.inner.replay_dead_letters(channel, after, max_rows)
        }

        fn replay_dead_letters_by_id<'a>(
            &'a self,
            ids: &'a [u64],
        ) -> NotifyStoreFuture<'a, DeadLetterReplay> {
            self.inner.replay_dead_letters_by_id(ids)
        }

        fn purge_dead_letters<'a>(
            &'a self,
            ids: &'a [u64],
        ) -> NotifyStoreFuture<'a, Result<u64, NotifyError>> {
            self.inner.purge_dead_letters(ids)
        }

        fn prune_dead_letters(
            &self,
            before: SystemTime,
            limit: usize,
        ) -> NotifyStoreFuture<'_, Result<u64, NotifyError>> {
            self.inner.prune_dead_letters(before, limit)
        }

        fn channel_status<'a>(
            &'a self,
            registered_channels: &'a [String],
        ) -> NotifyStoreFuture<'a, Result<Vec<ChannelStatus>, NotifyError>> {
            self.inner.channel_status(registered_channels)
        }

        fn channel_backlog<'a>(
            &'a self,
            known_channels: &'a [String],
            cap: u64,
        ) -> NotifyStoreFuture<'a, Result<Vec<ChannelStatus>, NotifyError>> {
            self.inner.channel_backlog(known_channels, cap)
        }
    }

    let custom = Arc::new(RejectingMemoryStore {
        inner: MemoryNotifyStore::default(),
        reject_id: "5002".to_owned(),
    });
    let mut running = PluginHarness::new()
        .state(InstalledUserPush::new(Arc::new(NoopPush)))
        .plugin(
            NotifyPlugin::new()
                .with_store(custom)
                .with_channel("webhook", CaptureChannel::default()),
        )
        .boot()
        .await
        .unwrap();
    let store = running.require_state::<NotifyStore>().unwrap();
    let user = |id| Recipient::user_of(GuardName::new("user").unwrap(), id);
    let first = user("5001");
    let second = user("5002");

    // 1. 默认原子批量入口对未实现原子批量的自定义后端在写前明确拒绝，0 条落库。
    let err = store
        .notify_many([first.clone(), second.clone()], Ping)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("atomic batch"), "{err}");
    assert_eq!(store.notifications(&first).unread_count().await.unwrap(), 0);
    assert_eq!(
        store.notifications(&second).unread_count().await.unwrap(),
        0
    );

    // 2. 显式逐条非原子入口在存在失败项时返回外层 Err(BatchFailed)，同时保留每人独立结果。
    let err = store
        .notify_many([first.clone(), second.clone()], Ping)
        .send_individually()
        .await
        .unwrap_err();
    let outcomes = err.into_batch_outcomes().expect("batch failed outcomes");
    assert_eq!(outcomes.len(), 2);
    assert_eq!(outcomes[0].0, first);
    assert!(outcomes[0].1.is_ok());
    assert_eq!(outcomes[1].0, second);
    assert!(outcomes[1].1.is_err());
    assert_eq!(store.notifications(&first).unread_count().await.unwrap(), 1);
    assert_eq!(
        store.notifications(&second).unread_count().await.unwrap(),
        0
    );
    running.shutdown().await.unwrap();
}
