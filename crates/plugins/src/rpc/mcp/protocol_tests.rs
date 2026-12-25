use super::events::tool_app_error_with;
use kxed_core::{
    AppErr, ErrorBody, ErrorFormatCtx, ErrorFormatter, ErrorSurface, OperationId,
    SharedErrorFormatter, StatusCode,
};
use serde_json::{Value, json};

struct TestFormatter;

impl ErrorFormatter for TestFormatter {
    fn format_error(&self, body: &ErrorBody, ctx: &ErrorFormatCtx<'_>) -> Option<Value> {
        assert_eq!(ctx.surface, ErrorSurface::Mcp);
        Some(json!({
            "class": "permission_denied",
            "reason": body.error,
            "message": body.message,
            "operation_id": ctx.operation_id,
        }))
    }
}

#[test]
fn mcp_tool_error_uses_shared_error_formatter_for_structured_content() {
    let err = AppErr::new(StatusCode::FORBIDDEN, "禁止停用超管")
        .with_code("admin_employee_last_super_admin");
    let fmt = SharedErrorFormatter::new(TestFormatter);
    let mut ext = kxed_core::http::Extensions::new();
    ext.insert(OperationId::new("op-88"));
    let out = tool_app_error_with(&err, Some(&fmt), None, Some(&ext));
    assert_eq!(out["isError"], true);
    assert_eq!(
        out["structuredContent"]["error"]["class"],
        "permission_denied"
    );
    assert_eq!(
        out["structuredContent"]["error"]["reason"],
        "admin_employee_last_super_admin"
    );
    assert_eq!(out["structuredContent"]["error"]["operation_id"], "op-88");
}
