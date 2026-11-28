use serde::{Deserialize, Serialize};

/// 账本账户记录（类 TigerBeetle 双边记账模型）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub id: u64,
    pub ledger: u32,
    pub debits_posted: u64,
    pub credits_posted: u64,
    pub allow_overdraft: bool,
}

impl Account {
    /// 计算账户净余额：`credits_posted - debits_posted`。
    pub fn balance(&self) -> i128 {
        i128::from(self.credits_posted) - i128::from(self.debits_posted)
    }

    pub fn to_view(&self) -> AccountView {
        AccountView {
            id: self.id,
            ledger: self.ledger,
            debits_posted: self.debits_posted,
            credits_posted: self.credits_posted,
            balance: self.balance(),
            allow_overdraft: self.allow_overdraft,
        }
    }
}

/// 对外返回的账户视图，包含计算好的净余额。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountView {
    pub id: u64,
    pub ledger: u32,
    pub debits_posted: u64,
    pub credits_posted: u64,
    pub balance: i128,
    pub allow_overdraft: bool,
}

/// 开户请求载荷。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateAccountRequest {
    pub id: u64,
    #[serde(default = "default_ledger")]
    pub ledger: u32,
    #[serde(default)]
    pub initial_balance: u64,
    #[serde(default)]
    pub allow_overdraft: bool,
}

fn default_ledger() -> u32 {
    1
}

/// 单笔双边转账记录。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transfer {
    pub id: u64,
    pub debit_account_id: u64,
    pub credit_account_id: u64,
    #[serde(default = "default_ledger")]
    pub ledger: u32,
    pub amount: u64,
}

/// 单笔转账校验失败原因（完全确定性）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferRejectReason {
    InvalidId,
    ZeroAmount,
    SameAccount,
    DuplicateTransferId,
    DebitAccountNotFound,
    CreditAccountNotFound,
    LedgerMismatch,
    InsufficientFunds,
    Overflow,
}

/// 逐条转账结果（用于 `atomic = false` 逐条结算模式与失败明细）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferOutcome {
    pub index: usize,
    pub transfer_id: u64,
    pub applied: bool,
    pub reason: Option<TransferRejectReason>,
}

/// 账本状态机统计信息。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerStats {
    pub account_count: usize,
    pub transfer_count: usize,
    pub total_debits: u128,
    pub total_credits: u128,
}

/// 账本状态机写命令。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LedgerCommand {
    CreateAccount(CreateAccountRequest),
    CreateTransfers {
        transfers: Vec<Transfer>,
        atomic: bool,
    },
}

/// 账本状态机写命令响应。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LedgerResponse {
    AccountCreated(AccountView),
    AccountAlreadyExists {
        id: u64,
    },
    InvalidAccountId,
    TransfersCommitted {
        applied: usize,
        outcomes: Vec<TransferOutcome>,
    },
    TransfersBatchRejected {
        failed_index: usize,
        transfer_id: u64,
        reason: TransferRejectReason,
    },
}

/// 账本状态机只读查询。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LedgerQuery {
    LookupAccount { id: u64 },
    LookupTransfer { id: u64 },
    Stats,
}

/// 账本状态机只读查询响应。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LedgerQueryResponse {
    Account(Option<AccountView>),
    Transfer(Option<Transfer>),
    Stats(LedgerStats),
}
