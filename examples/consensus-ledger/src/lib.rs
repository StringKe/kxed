pub mod ledger;

use kxed::plugins::consensus::{
    ClientRequestId, ConsensusConfig, ConsensusHandle, ConsensusPlugin, NodeRole,
};
use kxed::prelude::*;
use ledger::{
    CreateAccountRequest, LedgerCommand, LedgerQuery, LedgerQueryResponse, LedgerResponse,
    LedgerStateMachine, Transfer,
};
use serde::{Deserialize, Serialize};

/// HTTP 开户请求体，支持可选客户端幂等标识 `(client_id, request_seq)`。
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct CreateAccountHttpRequest {
    pub id: u64,
    #[serde(default = "default_ledger")]
    pub ledger: u32,
    #[serde(default)]
    pub initial_balance: u64,
    #[serde(default)]
    pub allow_overdraft: bool,
    pub client_id: Option<u64>,
    pub request_seq: Option<u64>,
}

/// HTTP 批量转账请求体，默认整批原子提交（`atomic = true`）。
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct CreateTransfersHttpRequest {
    pub transfers: Vec<Transfer>,
    #[serde(default = "default_atomic")]
    pub atomic: bool,
    pub client_id: Option<u64>,
    pub request_seq: Option<u64>,
}

/// 节点共识状态 HTTP 响应。
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct NodeStatusResponse {
    pub node_id: u64,
    pub role: NodeRole,
    pub current_term: u64,
    pub leader_id: Option<u64>,
    pub commit_index: u64,
    pub last_applied: u64,
    pub last_log_index: u64,
    pub last_snapshot_index: u64,
    pub accepting_writes: bool,
}

fn default_ledger() -> u32 {
    1
}

fn default_atomic() -> bool {
    true
}

/// 构造分布式账本应用：可选传入显式 `ConsensusConfig`（未传则读取 `consensus` 配置段，默认零配置单机直通）。
pub fn build_app(config: Option<ConsensusConfig>) -> App {
    let plugin = match config {
        Some(cfg) => ConsensusPlugin::new(LedgerStateMachine::new()).with_config(cfg),
        None => ConsensusPlugin::new(LedgerStateMachine::new()),
    };

    App::new()
        .routes(|router| {
            router
                .route("/accounts", post(create_account))
                .route("/accounts/{id}", get(lookup_account))
                .route("/transfers", post(create_transfers))
                .route("/status", get(cluster_status))
                .route("/snapshot", post(trigger_snapshot));
        })
        .plugin(plugin)
}

async fn propose_ledger(
    handle: &ConsensusHandle<LedgerStateMachine>,
    command: LedgerCommand,
    client_id: Option<u64>,
    request_seq: Option<u64>,
) -> Result<LedgerResponse, AppErr> {
    let response = match (client_id, request_seq) {
        (Some(cid), Some(seq)) => {
            handle
                .propose_idempotent(command, ClientRequestId::new(cid, seq))
                .await?
        }
        _ => handle.propose(command).await?,
    };
    Ok(response)
}

async fn create_account(
    ctx: AppCtx,
    Json(body): Json<CreateAccountHttpRequest>,
) -> Result<(StatusCode, Json<serde_json::Value>), AppErr> {
    let handle = ctx.require_state::<ConsensusHandle<LedgerStateMachine>>()?;
    let cmd = LedgerCommand::CreateAccount(CreateAccountRequest {
        id: body.id,
        ledger: body.ledger,
        initial_balance: body.initial_balance,
        allow_overdraft: body.allow_overdraft,
    });
    let resp = propose_ledger(&handle, cmd, body.client_id, body.request_seq).await?;
    match resp {
        LedgerResponse::AccountCreated(account) => {
            Ok((StatusCode::CREATED, Json(serde_json::json!(account))))
        }
        LedgerResponse::AccountAlreadyExists { id } => Ok((
            StatusCode::CONFLICT,
            Json(serde_json::json!({
                "error": "account_already_exists",
                "account_id": id,
            })),
        )),
        LedgerResponse::InvalidAccountId => Ok((
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "error": "invalid_account_id",
            })),
        )),
        other => Ok((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "unexpected": format!("{other:?}") })),
        )),
    }
}

async fn create_transfers(
    ctx: AppCtx,
    Json(body): Json<CreateTransfersHttpRequest>,
) -> Result<(StatusCode, Json<serde_json::Value>), AppErr> {
    let handle = ctx.require_state::<ConsensusHandle<LedgerStateMachine>>()?;
    let cmd = LedgerCommand::CreateTransfers {
        transfers: body.transfers,
        atomic: body.atomic,
    };
    let resp = propose_ledger(&handle, cmd, body.client_id, body.request_seq).await?;
    match resp {
        LedgerResponse::TransfersCommitted { applied, outcomes } => Ok((
            StatusCode::OK,
            Json(serde_json::json!({
                "status": "committed",
                "applied": applied,
                "outcomes": outcomes,
            })),
        )),
        LedgerResponse::TransfersBatchRejected {
            failed_index,
            transfer_id,
            reason,
        } => Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(serde_json::json!({
                "status": "rejected",
                "failed_index": failed_index,
                "transfer_id": transfer_id,
                "reason": reason,
            })),
        )),
        other => Ok((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "unexpected": format!("{other:?}") })),
        )),
    }
}

async fn lookup_account(
    Path(id): Path<u64>,
    ctx: AppCtx,
) -> Result<(StatusCode, Json<serde_json::Value>), AppErr> {
    let handle = ctx.require_state::<ConsensusHandle<LedgerStateMachine>>()?;
    match handle.read(LedgerQuery::LookupAccount { id }).await? {
        LedgerQueryResponse::Account(Some(account)) => {
            Ok((StatusCode::OK, Json(serde_json::json!(account))))
        }
        LedgerQueryResponse::Account(None) => Ok((
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({
                "error": "account_not_found",
                "account_id": id,
            })),
        )),
        _ => Ok((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": "unexpected_query_response" })),
        )),
    }
}

async fn cluster_status(ctx: AppCtx) -> Result<Json<NodeStatusResponse>, AppErr> {
    let handle = ctx.require_state::<ConsensusHandle<LedgerStateMachine>>()?;
    let status = handle.status()?;
    Ok(Json(NodeStatusResponse {
        node_id: status.node_id,
        role: status.role,
        current_term: status.current_term,
        leader_id: status.leader_id,
        commit_index: status.commit_index,
        last_applied: status.last_applied,
        last_log_index: status.last_log_index,
        last_snapshot_index: status.last_snapshot_index,
        accepting_writes: status.accepting_writes,
    }))
}

async fn trigger_snapshot(ctx: AppCtx) -> Result<Json<serde_json::Value>, AppErr> {
    let handle = ctx.require_state::<ConsensusHandle<LedgerStateMachine>>()?;
    let meta = handle.trigger_snapshot().await?;
    Ok(Json(serde_json::json!({
        "last_included_index": meta.last_included_index,
        "last_included_term": meta.last_included_term,
        "size_bytes": meta.size_bytes,
    })))
}
