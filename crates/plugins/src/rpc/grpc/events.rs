//! gRPC 统一脱敏事件发射钩子与认证错误分类辅助。

use kxed_core::AppErr;
use kxed_core::http::StatusCode;
use std::sync::Arc;

/// gRPC 调用或鉴权事件结果分类（脱敏摘要）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum GrpcEventOutcome {
    /// 调用已放行并完成（或已建立响应流）。
    Allowed,
    /// 认证缺失、失效或凭据无效（gRPC `UNAUTHENTICATED` / 16）。
    Unauthenticated,
    /// 认证通过但无权限或跨站被拒（gRPC `PERMISSION_DENIED` / 7）。
    Forbidden,
    /// 认证或下游依赖不可用（gRPC `UNAVAILABLE` / 14）。
    Unavailable,
    /// 方法未找到、解码失败或业务错误。
    Error,
}

/// gRPC 脱敏事件载荷（严禁携带 Bearer 令牌、Cookie 或 protobuf 请求报文原文）。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct GrpcEvent {
    pub method: String,
    pub procedure: Option<String>,
    pub subject: Option<String>,
    pub tenant: Option<String>,
    pub request_id: Option<String>,
    pub outcome: GrpcEventOutcome,
    pub grpc_code: i32,
    pub error_code: Option<String>,
}

/// gRPC 脱敏事件发射钩子：预留给宿主桥接 `EventEmitter`、审计表或监控指标。
pub trait GrpcEventHook: Send + Sync + 'static {
    fn on_event(&self, event: GrpcEvent);
}

impl<F> GrpcEventHook for F
where
    F: Fn(GrpcEvent) + Send + Sync + 'static,
{
    fn on_event(&self, event: GrpcEvent) {
        self(event);
    }
}

pub(crate) type SharedGrpcEventHook = Arc<dyn GrpcEventHook>;

pub(crate) fn emit_grpc_event(hook: Option<&SharedGrpcEventHook>, event: GrpcEvent) {
    if let Some(hook) = hook {
        hook.on_event(event);
    }
}

pub(crate) fn outcome_from_app_err(error: &AppErr) -> GrpcEventOutcome {
    match error.status() {
        StatusCode::UNAUTHORIZED => GrpcEventOutcome::Unauthenticated,
        StatusCode::FORBIDDEN => GrpcEventOutcome::Forbidden,
        StatusCode::SERVICE_UNAVAILABLE => GrpcEventOutcome::Unavailable,
        _ => GrpcEventOutcome::Error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rpc::grpc::status::grpc_code_of;
    use std::sync::Mutex;

    #[test]
    fn grpc_auth_error_outcomes_and_event_hook_stay_consistent_and_desensitized() {
        assert_eq!(
            outcome_from_app_err(&AppErr::unauthorized()),
            GrpcEventOutcome::Unauthenticated
        );
        assert_eq!(grpc_code_of(&AppErr::unauthorized()), 16);
        assert_eq!(
            outcome_from_app_err(&AppErr::forbidden()),
            GrpcEventOutcome::Forbidden
        );
        assert_eq!(grpc_code_of(&AppErr::forbidden()), 7);
        assert_eq!(
            outcome_from_app_err(&AppErr::authentication_unavailable()),
            GrpcEventOutcome::Unavailable
        );
        assert_eq!(grpc_code_of(&AppErr::authentication_unavailable()), 14);

        let recorded: Arc<Mutex<Vec<GrpcEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&recorded);
        let hook: SharedGrpcEventHook = Arc::new(move |ev: GrpcEvent| {
            sink.lock().unwrap().push(ev);
        });
        emit_grpc_event(
            Some(&hook),
            GrpcEvent {
                method: "ListOrders".to_owned(),
                procedure: Some("orders.list".to_owned()),
                subject: Some("emp_1".to_owned()),
                tenant: Some("acme".to_owned()),
                request_id: Some("req-grpc-1".to_owned()),
                outcome: GrpcEventOutcome::Unauthenticated,
                grpc_code: 16,
                error_code: Some("unauthenticated".to_owned()),
            },
        );
        let list = recorded.lock().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].grpc_code, 16);
        assert_eq!(list[0].error_code.as_deref(), Some("unauthenticated"));
    }
}
