use std::sync::Arc;
use std::time::Duration;

use kxed_ledger::{
    Account, AccountFlags, ColdTransferLookup, CommitReceipt, CommittedBatch, CreateAccountResult,
    CreateTransferResult, GroupSnapshot, GroupState, LedgerCommitEvent, LedgerError,
    LedgerRuntimeConfig, LedgerService, LedgerStore, LocalLedgerPlacement, MemoryLedgerStore,
    StoreError, StoreFuture, Transfer, TransferFlags,
};
use parking_lot::Mutex;
use tokio::sync::{Notify, oneshot};

const TEST_DEADLINE: Duration = Duration::from_secs(10);
const PENDING_OBSERVE_WINDOW: Duration = Duration::from_millis(40);

struct ArmedGate {
    entered: Arc<Notify>,
    decision_rx: oneshot::Receiver<bool>,
}

struct BlockingStore {
    inner: MemoryLedgerStore,
    gate: Mutex<Option<ArmedGate>>,
}

impl BlockingStore {
    fn new() -> Self {
        Self {
            inner: MemoryLedgerStore::new(),
            gate: Mutex::new(None),
        }
    }

    fn arm_next_commit(&self) -> (Arc<Notify>, oneshot::Sender<bool>) {
        let entered = Arc::new(Notify::new());
        let (tx, rx) = oneshot::channel();
        *self.gate.lock() = Some(ArmedGate {
            entered: Arc::clone(&entered),
            decision_rx: rx,
        });
        (entered, tx)
    }
}

impl LedgerStore for BlockingStore {
    fn claim_group<'a>(
        &'a self,
        group_id: &'a str,
        fence: u64,
    ) -> StoreFuture<'a, Result<GroupState, StoreError>> {
        self.inner.claim_group(group_id, fence)
    }

    fn commit_batch<'a>(
        &'a self,
        group_id: &'a str,
        fence: u64,
        batch: &'a CommittedBatch,
    ) -> StoreFuture<'a, Result<CommitReceipt, StoreError>> {
        if let Some(gate) = self.gate.lock().take() {
            return Box::pin(async move {
                gate.entered.notify_one();
                if gate.decision_rx.await.unwrap_or(false) {
                    self.inner.commit_batch(group_id, fence, batch).await
                } else {
                    Err(StoreError::Unavailable(
                        "blocked commit rejected".to_owned(),
                    ))
                }
            });
        }
        self.inner.commit_batch(group_id, fence, batch)
    }

    fn load_account<'a>(
        &'a self,
        group_id: &'a str,
        account_id: u128,
    ) -> StoreFuture<'a, Result<Option<Account>, StoreError>> {
        self.inner.load_account(group_id, account_id)
    }

    fn load_transfer<'a>(
        &'a self,
        group_id: &'a str,
        transfer_id: u128,
    ) -> StoreFuture<'a, Result<ColdTransferLookup, StoreError>> {
        self.inner.load_transfer(group_id, transfer_id)
    }

    fn load_events_since<'a>(
        &'a self,
        group_id: &'a str,
        after_seq: u64,
        limit: usize,
    ) -> StoreFuture<'a, Result<Vec<LedgerCommitEvent>, StoreError>> {
        self.inner.load_events_since(group_id, after_seq, limit)
    }

    fn save_snapshot<'a>(
        &'a self,
        group_id: &'a str,
        fence: u64,
        snapshot: &'a GroupSnapshot,
    ) -> StoreFuture<'a, Result<(), StoreError>> {
        self.inner.save_snapshot(group_id, fence, snapshot)
    }
}

fn new_service(store: &Arc<BlockingStore>) -> LedgerService {
    LedgerService::new(
        store.clone(),
        Arc::new(LocalLedgerPlacement::new()),
        LedgerRuntimeConfig::default(),
    )
}

async fn setup_pair(store: &Arc<BlockingStore>, group: &str) -> LedgerService {
    let service = new_service(store);
    service
        .create_accounts(
            group,
            vec![
                Account::new(1, 1, 100, AccountFlags::NONE),
                Account::new(2, 1, 101, AccountFlags::NONE),
            ],
        )
        .await
        .expect("init accounts");
    service
}

fn tx(id: u128, amount: u128) -> Vec<Transfer> {
    vec![Transfer::new(id, 1, 2, amount, 1, 10, TransferFlags::NONE)]
}

async fn credits(service: &LedgerService, group: &str) -> u128 {
    service
        .account(group, 2)
        .await
        .unwrap()
        .unwrap()
        .credits_posted
}

fn spawn_tx(
    service: &LedgerService,
    group: &'static str,
    transfers: Vec<Transfer>,
) -> tokio::task::JoinHandle<Result<Vec<CreateTransferResult>, LedgerError>> {
    let svc = service.clone();
    tokio::spawn(async move { svc.create_transfers(group, transfers).await })
}

#[tokio::test]
async fn blocked_commit_reject_and_allow_visibility_with_rebuild() {
    tokio::time::timeout(TEST_DEADLINE, async {
        let store = Arc::new(BlockingStore::new());
        let group = "vis-reject-allow";
        let service = setup_pair(&store, group).await;

        // 1. 阻断期间并发读只见已确认余额 0，重复单等待回执；拒绝后全部唤醒并返回 Indeterminate。
        let (entered, decide) = store.arm_next_commit();
        let first = spawn_tx(&service, group, tx(100, 10));
        entered.notified().await;

        let sr = service.clone();
        let st = service.clone();
        let reader = tokio::spawn(async move { sr.account(group, 2).await });
        let tb = tokio::spawn(async move { st.trial_balance(group, 1).await });
        assert_eq!(reader.await.unwrap().unwrap().unwrap().credits_posted, 0);
        assert_eq!(tb.await.unwrap().unwrap().credits_posted, 0);

        let repeat = spawn_tx(&service, group, tx(100, 10));
        tokio::time::sleep(PENDING_OBSERVE_WINDOW).await;
        assert!(!first.is_finished() && !repeat.is_finished());

        decide.send(false).expect("reject");
        assert!(matches!(
            first.await.unwrap(),
            Err(LedgerError::Indeterminate { .. })
        ));
        assert!(matches!(
            repeat.await.unwrap(),
            Err(LedgerError::Indeterminate { .. })
        ));

        // 旧分片被隔离驱逐后自动重建，余额仍为 0；再次阻断并放行后重复单才得 Exists。
        assert_eq!(credits(&service, group).await, 0);
        let (entered, decide) = store.arm_next_commit();
        let first = spawn_tx(&service, group, tx(100, 10));
        entered.notified().await;
        assert_eq!(credits(&service, group).await, 0);
        let repeat = spawn_tx(&service, group, tx(100, 10));
        tokio::time::sleep(PENDING_OBSERVE_WINDOW).await;
        assert!(!repeat.is_finished());

        decide.send(true).expect("allow");
        assert_eq!(
            first.await.unwrap().unwrap(),
            vec![CreateTransferResult::Ok {
                effective_amount: 10
            }]
        );
        assert_eq!(
            repeat.await.unwrap().unwrap(),
            vec![CreateTransferResult::Exists]
        );
        assert_eq!(credits(&service, group).await, 10);
        service.shutdown().await.unwrap();

        // 新服务实例冷重建后余额与幂等去重稳定一致。
        let recovered = new_service(&store);
        assert_eq!(credits(&recovered, group).await, 10);
        assert_eq!(
            recovered
                .create_transfers(group, tx(100, 10))
                .await
                .unwrap(),
            vec![CreateTransferResult::Exists]
        );
        recovered.shutdown().await.unwrap();
    })
    .await
    .expect("bounded test timeout");
}

#[tokio::test]
async fn blocked_commit_same_id_different_payload_and_cancellation() {
    tokio::time::timeout(TEST_DEADLINE, async {
        let store = Arc::new(BlockingStore::new());
        let group = "vis-conflict-cancel";
        let service = setup_pair(&store, group).await;

        // 1. 同 ID 不同内容在落盘被拒绝时不得提前报 ExistsWithDifferentPayload。
        let (entered, decide) = store.arm_next_commit();
        let first = spawn_tx(&service, group, tx(100, 10));
        entered.notified().await;
        let conflict = spawn_tx(&service, group, tx(100, 20));
        tokio::time::sleep(PENDING_OBSERVE_WINDOW).await;
        assert!(!conflict.is_finished());

        decide.send(false).expect("reject conflict");
        assert!(matches!(
            first.await.unwrap(),
            Err(LedgerError::Indeterminate { .. })
        ));
        assert!(matches!(
            conflict.await.unwrap(),
            Err(LedgerError::Indeterminate { .. })
        ));
        assert_eq!(
            service.create_transfers(group, tx(100, 20)).await.unwrap(),
            vec![CreateTransferResult::Ok {
                effective_amount: 20
            }]
        );

        // 2. 同 ID 不同内容在落盘放行后返回 ExistsWithDifferentPayload。
        let (entered, decide) = store.arm_next_commit();
        let first = spawn_tx(&service, group, tx(200, 10));
        entered.notified().await;
        let conflict = spawn_tx(&service, group, tx(200, 30));
        tokio::time::sleep(PENDING_OBSERVE_WINDOW).await;
        assert!(!conflict.is_finished());

        decide.send(true).expect("allow conflict");
        assert_eq!(
            first.await.unwrap().unwrap(),
            vec![CreateTransferResult::Ok {
                effective_amount: 10
            }]
        );
        assert_eq!(
            conflict.await.unwrap().unwrap(),
            vec![CreateTransferResult::ExistsWithDifferentPayload]
        );

        // 3. 首笔调用方取消后，放行提交仍唤醒共享等待的重复请求且状态完整落盘。
        let (entered, decide) = store.arm_next_commit();
        let first = spawn_tx(&service, group, tx(300, 5));
        entered.notified().await;
        let repeat = spawn_tx(&service, group, tx(300, 5));
        tokio::time::sleep(PENDING_OBSERVE_WINDOW).await;
        first.abort();
        let _ = first.await;
        assert!(!repeat.is_finished());

        decide.send(true).expect("allow after cancel");
        assert_eq!(
            repeat.await.unwrap().unwrap(),
            vec![CreateTransferResult::Exists]
        );
        assert_eq!(credits(&service, group).await, 35);
        service.shutdown().await.unwrap();
    })
    .await
    .expect("bounded test timeout");
}

#[tokio::test]
async fn blocked_create_accounts_hides_uncommitted_account_until_receipt() {
    tokio::time::timeout(TEST_DEADLINE, async {
        let store = Arc::new(BlockingStore::new());
        let group = "vis-accounts";
        let service = new_service(&store);
        let acc = || vec![Account::new(10, 1, 100, AccountFlags::NONE)];

        let (entered, decide) = store.arm_next_commit();
        let s1 = service.clone();
        let first = tokio::spawn(async move { s1.create_accounts(group, acc()).await });
        entered.notified().await;

        assert_eq!(service.account(group, 10).await.unwrap(), None);
        let s2 = service.clone();
        let repeat = tokio::spawn(async move { s2.create_accounts(group, acc()).await });
        tokio::time::sleep(PENDING_OBSERVE_WINDOW).await;
        assert!(!repeat.is_finished());

        decide.send(false).expect("reject account create");
        assert!(matches!(
            first.await.unwrap(),
            Err(LedgerError::Indeterminate { .. })
        ));
        assert!(matches!(
            repeat.await.unwrap(),
            Err(LedgerError::Indeterminate { .. })
        ));

        assert_eq!(service.account(group, 10).await.unwrap(), None);
        assert_eq!(
            service.create_accounts(group, acc()).await.unwrap(),
            vec![CreateAccountResult::Ok]
        );
        assert!(service.account(group, 10).await.unwrap().is_some());
        service.shutdown().await.unwrap();
    })
    .await
    .expect("bounded test timeout");
}
