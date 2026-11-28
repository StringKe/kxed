mod types;

pub use types::{
    Account, AccountView, CreateAccountRequest, LedgerCommand, LedgerQuery, LedgerQueryResponse,
    LedgerResponse, LedgerStats, Transfer, TransferOutcome, TransferRejectReason,
};

use kxed::plugins::consensus::{CommittedEntry, ConsensusError, StateMachine};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Serialize, Deserialize)]
struct LedgerSnapshot {
    accounts: BTreeMap<u64, Account>,
    transfers: BTreeMap<u64, Transfer>,
}

/// 确定性双边记账状态机：
/// - 无浮点运算、无系统时钟依赖，相同提交日志顺序在所有副本上产生严格一致状态。
/// - 支持整批原子转账（任一笔余额不足或非法则整批拒绝）与逐条确定性结算两种模式。
#[derive(Clone, Debug, Default)]
pub struct LedgerStateMachine {
    accounts: BTreeMap<u64, Account>,
    transfers: BTreeMap<u64, Transfer>,
}

impl LedgerStateMachine {
    pub fn new() -> Self {
        Self::default()
    }

    fn apply_create_account(&mut self, req: &CreateAccountRequest) -> LedgerResponse {
        if req.id == 0 {
            return LedgerResponse::InvalidAccountId;
        }
        if self.accounts.contains_key(&req.id) {
            return LedgerResponse::AccountAlreadyExists { id: req.id };
        }
        let account = Account {
            id: req.id,
            ledger: req.ledger,
            debits_posted: 0,
            credits_posted: req.initial_balance,
            allow_overdraft: req.allow_overdraft,
        };
        let view = account.to_view();
        self.accounts.insert(req.id, account);
        LedgerResponse::AccountCreated(view)
    }

    fn validate_and_apply_one(
        accounts: &mut BTreeMap<u64, Account>,
        existing_transfers: &BTreeMap<u64, Transfer>,
        batch_transfer_ids: &mut BTreeSet<u64>,
        transfer: &Transfer,
    ) -> Result<(), TransferRejectReason> {
        if transfer.id == 0 {
            return Err(TransferRejectReason::InvalidId);
        }
        if transfer.amount == 0 {
            return Err(TransferRejectReason::ZeroAmount);
        }
        if transfer.debit_account_id == transfer.credit_account_id {
            return Err(TransferRejectReason::SameAccount);
        }
        if existing_transfers.contains_key(&transfer.id)
            || batch_transfer_ids.contains(&transfer.id)
        {
            return Err(TransferRejectReason::DuplicateTransferId);
        }

        let debit = accounts
            .get(&transfer.debit_account_id)
            .ok_or(TransferRejectReason::DebitAccountNotFound)?;
        let credit = accounts
            .get(&transfer.credit_account_id)
            .ok_or(TransferRejectReason::CreditAccountNotFound)?;

        if debit.ledger != transfer.ledger || credit.ledger != transfer.ledger {
            return Err(TransferRejectReason::LedgerMismatch);
        }

        let new_debits = debit
            .debits_posted
            .checked_add(transfer.amount)
            .ok_or(TransferRejectReason::Overflow)?;
        if !debit.allow_overdraft && new_debits > debit.credits_posted {
            return Err(TransferRejectReason::InsufficientFunds);
        }
        let new_credits = credit
            .credits_posted
            .checked_add(transfer.amount)
            .ok_or(TransferRejectReason::Overflow)?;

        if let Some(acc) = accounts.get_mut(&transfer.debit_account_id) {
            acc.debits_posted = new_debits;
        }
        if let Some(acc) = accounts.get_mut(&transfer.credit_account_id) {
            acc.credits_posted = new_credits;
        }
        batch_transfer_ids.insert(transfer.id);
        Ok(())
    }

    fn apply_create_transfers(&mut self, transfers: &[Transfer], atomic: bool) -> LedgerResponse {
        if atomic {
            // 仅复制本批涉及到的账户到暂存表做原子预演，全部通过后一次性提交。
            let mut staged_accounts = BTreeMap::new();
            for tx in transfers {
                if let Some(acc) = self.accounts.get(&tx.debit_account_id) {
                    staged_accounts
                        .entry(tx.debit_account_id)
                        .or_insert_with(|| acc.clone());
                }
                if let Some(acc) = self.accounts.get(&tx.credit_account_id) {
                    staged_accounts
                        .entry(tx.credit_account_id)
                        .or_insert_with(|| acc.clone());
                }
            }
            let mut batch_ids = BTreeSet::new();
            let mut outcomes = Vec::with_capacity(transfers.len());
            for (index, tx) in transfers.iter().enumerate() {
                match Self::validate_and_apply_one(
                    &mut staged_accounts,
                    &self.transfers,
                    &mut batch_ids,
                    tx,
                ) {
                    Ok(()) => outcomes.push(TransferOutcome {
                        index,
                        transfer_id: tx.id,
                        applied: true,
                        reason: None,
                    }),
                    Err(reason) => {
                        return LedgerResponse::TransfersBatchRejected {
                            failed_index: index,
                            transfer_id: tx.id,
                            reason,
                        };
                    }
                }
            }
            for (id, acc) in staged_accounts {
                self.accounts.insert(id, acc);
            }
            for tx in transfers {
                self.transfers.insert(tx.id, tx.clone());
            }
            return LedgerResponse::TransfersCommitted {
                applied: transfers.len(),
                outcomes,
            };
        }

        let mut batch_ids = BTreeSet::new();
        let mut outcomes = Vec::with_capacity(transfers.len());
        let mut applied = 0usize;
        for (index, tx) in transfers.iter().enumerate() {
            match Self::validate_and_apply_one(
                &mut self.accounts,
                &self.transfers,
                &mut batch_ids,
                tx,
            ) {
                Ok(()) => {
                    self.transfers.insert(tx.id, tx.clone());
                    applied += 1;
                    outcomes.push(TransferOutcome {
                        index,
                        transfer_id: tx.id,
                        applied: true,
                        reason: None,
                    });
                }
                Err(reason) => {
                    outcomes.push(TransferOutcome {
                        index,
                        transfer_id: tx.id,
                        applied: false,
                        reason: Some(reason),
                    });
                }
            }
        }
        LedgerResponse::TransfersCommitted { applied, outcomes }
    }
}

impl StateMachine for LedgerStateMachine {
    type Command = LedgerCommand;
    type Response = LedgerResponse;
    type Query = LedgerQuery;
    type QueryResponse = LedgerQueryResponse;

    fn apply_batch(&mut self, entries: &[CommittedEntry<Self::Command>]) -> Vec<Self::Response> {
        let mut responses = Vec::with_capacity(entries.len());
        for entry in entries {
            let response = match &entry.command {
                LedgerCommand::CreateAccount(req) => self.apply_create_account(req),
                LedgerCommand::CreateTransfers { transfers, atomic } => {
                    self.apply_create_transfers(transfers, *atomic)
                }
            };
            responses.push(response);
        }
        responses
    }

    fn query(&self, query: &Self::Query) -> Self::QueryResponse {
        match query {
            LedgerQuery::LookupAccount { id } => {
                LedgerQueryResponse::Account(self.accounts.get(id).map(Account::to_view))
            }
            LedgerQuery::LookupTransfer { id } => {
                LedgerQueryResponse::Transfer(self.transfers.get(id).cloned())
            }
            LedgerQuery::Stats => {
                let total_debits = self
                    .accounts
                    .values()
                    .map(|a| u128::from(a.debits_posted))
                    .sum();
                let total_credits = self
                    .accounts
                    .values()
                    .map(|a| u128::from(a.credits_posted))
                    .sum();
                LedgerQueryResponse::Stats(LedgerStats {
                    account_count: self.accounts.len(),
                    transfer_count: self.transfers.len(),
                    total_debits,
                    total_credits,
                })
            }
        }
    }

    fn snapshot(&self) -> Vec<u8> {
        let snap = LedgerSnapshot {
            accounts: self.accounts.clone(),
            transfers: self.transfers.clone(),
        };
        postcard::to_stdvec(&snap).unwrap_or_default()
    }

    fn install_snapshot(&mut self, data: &[u8]) -> Result<(), ConsensusError> {
        if data.is_empty() {
            self.accounts.clear();
            self.transfers.clear();
            return Ok(());
        }
        let snap: LedgerSnapshot = postcard::from_bytes(data).map_err(|err| {
            ConsensusError::snapshot(format!("decode LedgerStateMachine snapshot: {err}"))
        })?;
        self.accounts = snap.accounts;
        self.transfers = snap.transfers;
        Ok(())
    }
}
