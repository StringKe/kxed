//! 个人 API Token（PAT）领域契约与 Livecell 自助管理页面：明文令牌仅在签发当次展示，不写入持久化快照与列表摘要。

mod mcp;
mod model;
mod page;
mod render;
mod service;

pub use mcp::{render_mcp_guide, McpEndpoint, McpGuideConfig};

pub use model::{
    expiry_choices, is_valid_ability_code, is_valid_api_token_name, validate_ability_catalog,
    validate_issue_request, AbilityOption, ApiTokenError, ApiTokenSummary, IssueApiTokenRequest,
    IssuedApiToken, API_TOKEN_EXPIRY_PRESETS, MAX_API_TOKEN_ABILITIES, MAX_API_TOKEN_DAYS,
    MAX_API_TOKEN_NAME_BYTES, MAX_API_TOKEN_NAME_CHARS,
};
pub use page::{
    ApiTokensPage, ACTION_ASK_REVOKE, ACTION_CANCEL_REVOKE, ACTION_CONFIRM_REVOKE,
    ACTION_DISMISS_TOKEN, ACTION_ISSUE, ACTION_RETRY,
};
pub use render::{format_timestamp, format_timestamp_in_tz};
pub use service::{ApiTokenService, SharedApiTokenService};

pub const API_TOKENS_STYLE: crate::Style = crate::style!(file: "assets/api-tokens.css");
