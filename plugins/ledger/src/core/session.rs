//! 多人高频局内子账本：纯内存定长整数、零 I/O，用于房间/撮合会话与净额结算。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::transfer::{Transfer, TransferFlags};

/// 局内子账本操作错误。
#[derive(Copy, Clone, Debug, Eq, PartialEq, Error)]
#[non_exhaustive]
pub enum SessionError {
    #[error("session already settled")]
    AlreadySettled,
    #[error("invalid seat account id")]
    InvalidAccount,
    #[error("seat not found")]
    SeatNotFound,
    #[error("same source and destination seat")]
    SameSeat,
    #[error("amount must be non-zero")]
    ZeroAmount,
    #[error("insufficient seat balance")]
    InsufficientBalance,
    #[error("integer overflow")]
    Overflow,
}

/// 单个座位在局内的带入与实时余额。
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SeatBalance {
    pub account_id: u128,
    pub buy_in: u128,
    pub current: u128,
}

/// 局内检查点快照，可用于高频容灾持久化或观战同步。
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SessionCheckpoint {
    pub session_id: u128,
    pub ledger: u32,
    pub seq: u64,
    pub timestamp_ms: u64,
    pub seats: Vec<SeatBalance>,
    pub total_balance: u128,
}

/// 会话结束后的单座位净额结算项（`net_delta = final_balance - buy_in`）。
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SettlementEntry {
    pub account_id: u128,
    pub buy_in: u128,
    pub final_balance: u128,
    pub net_delta: i128,
}

/// 多人高频局内子账本，保证局内总筹码严格守恒并可导出主账本净额结算链。
#[derive(Clone, Debug)]
pub struct SessionLedger {
    session_id: u128,
    ledger: u32,
    seq: u64,
    settled: bool,
    total_chips: u128,
    seats: BTreeMap<u128, SeatBalance>,
}

impl SessionLedger {
    pub fn new(session_id: u128, ledger: u32) -> Self {
        Self {
            session_id,
            ledger,
            seq: 0,
            settled: false,
            total_chips: 0,
            seats: BTreeMap::new(),
        }
    }

    pub fn session_id(&self) -> u128 {
        self.session_id
    }

    pub fn ledger(&self) -> u32 {
        self.ledger
    }

    pub fn seq(&self) -> u64 {
        self.seq
    }

    pub fn is_settled(&self) -> bool {
        self.settled
    }

    pub fn seat(&self, account_id: u128) -> Option<SeatBalance> {
        self.seats.get(&account_id).copied()
    }

    /// 座位带入（或中途追加带入），返回该座位最新实时余额。
    pub fn buy_in(&mut self, account_id: u128, amount: u128) -> Result<u128, SessionError> {
        if self.settled {
            return Err(SessionError::AlreadySettled);
        }
        if account_id == 0 {
            return Err(SessionError::InvalidAccount);
        }
        if amount == 0 {
            return Err(SessionError::ZeroAmount);
        }

        let new_total = self
            .total_chips
            .checked_add(amount)
            .ok_or(SessionError::Overflow)?;
        let entry = self.seats.entry(account_id).or_insert(SeatBalance {
            account_id,
            buy_in: 0,
            current: 0,
        });
        let new_buy_in = entry
            .buy_in
            .checked_add(amount)
            .ok_or(SessionError::Overflow)?;
        let new_current = entry
            .current
            .checked_add(amount)
            .ok_or(SessionError::Overflow)?;
        entry.buy_in = new_buy_in;
        entry.current = new_current;
        self.total_chips = new_total;
        self.seq = self.seq.saturating_add(1);
        Ok(new_current)
    }

    /// 局内高频零延迟划转，严格要求付款座位余额充足。
    pub fn transfer(&mut self, from: u128, to: u128, amount: u128) -> Result<(), SessionError> {
        if self.settled {
            return Err(SessionError::AlreadySettled);
        }
        if from == to {
            return Err(SessionError::SameSeat);
        }
        if amount == 0 {
            return Err(SessionError::ZeroAmount);
        }
        let from_cur = self
            .seats
            .get(&from)
            .ok_or(SessionError::SeatNotFound)?
            .current;
        let to_cur = self
            .seats
            .get(&to)
            .ok_or(SessionError::SeatNotFound)?
            .current;
        let new_from = from_cur
            .checked_sub(amount)
            .ok_or(SessionError::InsufficientBalance)?;
        let new_to = to_cur.checked_add(amount).ok_or(SessionError::Overflow)?;

        self.seats.get_mut(&from).expect("checked").current = new_from;
        self.seats.get_mut(&to).expect("checked").current = new_to;
        self.seq = self.seq.saturating_add(1);
        Ok(())
    }

    /// 按付款座位可用余额截断的局内划转（用于 All-In / 破产保护），返回实际划转额。
    pub fn transfer_up_to(
        &mut self,
        from: u128,
        to: u128,
        max_amount: u128,
    ) -> Result<u128, SessionError> {
        if self.settled {
            return Err(SessionError::AlreadySettled);
        }
        if from == to {
            return Err(SessionError::SameSeat);
        }
        let from_cur = self
            .seats
            .get(&from)
            .ok_or(SessionError::SeatNotFound)?
            .current;
        let to_cur = self
            .seats
            .get(&to)
            .ok_or(SessionError::SeatNotFound)?
            .current;
        let effective = max_amount.min(from_cur);
        if effective == 0 {
            return Ok(0);
        }
        let new_to = to_cur
            .checked_add(effective)
            .ok_or(SessionError::Overflow)?;
        self.seats.get_mut(&from).expect("checked").current = from_cur - effective;
        self.seats.get_mut(&to).expect("checked").current = new_to;
        self.seq = self.seq.saturating_add(1);
        Ok(effective)
    }

    /// 导出局内只读检查点快照。
    pub fn checkpoint(&self, timestamp_ms: u64) -> SessionCheckpoint {
        let seats: Vec<SeatBalance> = self.seats.values().copied().collect();
        SessionCheckpoint {
            session_id: self.session_id,
            ledger: self.ledger,
            seq: self.seq,
            timestamp_ms,
            seats,
            total_balance: self.total_chips,
        }
    }

    /// 校验局内筹码守恒：`SUM(current) == SUM(buy_in)`。
    pub fn is_conserved(&self) -> bool {
        let mut total_buy_in = 0u128;
        let mut total_current = 0u128;
        for seat in self.seats.values() {
            let Some(next_buy_in) = total_buy_in.checked_add(seat.buy_in) else {
                return false;
            };
            let Some(next_current) = total_current.checked_add(seat.current) else {
                return false;
            };
            total_buy_in = next_buy_in;
            total_current = next_current;
        }
        total_buy_in == total_current
    }

    /// 封账并生成最终净额结算表，封账后禁止继续带入或划转。
    pub fn settle(&mut self) -> Result<Vec<SettlementEntry>, SessionError> {
        if self.settled {
            return Err(SessionError::AlreadySettled);
        }
        let mut entries = Vec::with_capacity(self.seats.len());
        for seat in self.seats.values() {
            let net_delta = signed_diff(seat.current, seat.buy_in)?;
            entries.push(SettlementEntry {
                account_id: seat.account_id,
                buy_in: seat.buy_in,
                final_balance: seat.current,
                net_delta,
            });
        }
        self.settled = true;
        Ok(entries)
    }

    /// 将净额结算表转换为原子 `LINKED` 主账本回写流水（经由房间托管户 `escrow_account_id` 退还剩余筹码）。
    pub fn build_payout_transfers(
        &self,
        escrow_account_id: u128,
        base_transfer_id: u128,
        code: u16,
    ) -> Result<Vec<Transfer>, SessionError> {
        let mut transfers = Vec::new();
        for (idx, seat) in self.seats.values().filter(|s| s.current > 0).enumerate() {
            let transfer_id = base_transfer_id
                .checked_add(idx as u128)
                .ok_or(SessionError::Overflow)?;
            transfers.push(Transfer::new(
                transfer_id,
                escrow_account_id,
                seat.account_id,
                seat.current,
                self.ledger,
                code,
                TransferFlags::LINKED,
            ));
        }
        if let Some(last) = transfers.last_mut() {
            last.flags.remove(TransferFlags::LINKED);
        }
        Ok(transfers)
    }
}

fn signed_diff(final_balance: u128, buy_in: u128) -> Result<i128, SessionError> {
    if final_balance >= buy_in {
        i128::try_from(final_balance - buy_in).map_err(|_| SessionError::Overflow)
    } else {
        let diff = buy_in - final_balance;
        if diff == (i128::MAX as u128) + 1 {
            Ok(i128::MIN)
        } else {
            i128::try_from(diff)
                .map(|v| -v)
                .map_err(|_| SessionError::Overflow)
        }
    }
}
