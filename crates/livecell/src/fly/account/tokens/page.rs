use super::{
    expiry_choices, render, validate_issue_request, AbilityOption, ApiTokenError, ApiTokenSummary,
    IssueApiTokenRequest, IssuedApiToken, SharedApiTokenService, API_TOKENS_STYLE,
};
use crate::sdui::{
    ComponentEvent, ComponentOperation, EventCtx, Language, LiveComponent, LiveError, LiveResult,
    MountCtx, RenderCtx, RenderSink, Style, Viewer,
};
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::Arc;

pub const ACTION_ISSUE: &str = "issue";
pub const ACTION_ASK_REVOKE: &str = "ask_revoke";
pub const ACTION_CANCEL_REVOKE: &str = "cancel_revoke";
pub const ACTION_CONFIRM_REVOKE: &str = "confirm_revoke";
pub const ACTION_DISMISS_TOKEN: &str = "dismiss_token";
pub const ACTION_RETRY: &str = "retry";

/// 个人 API Token 自助管理 Livecell 页面组件：一次性明文仅驻留在当次内存状态中，绝不写入 `schema_state()`。
pub struct ApiTokensPage {
    pub(super) service: SharedApiTokenService,
    pub(super) abilities: Arc<[AbilityOption]>,
    pub(super) tokens: Vec<ApiTokenSummary>,
    pub(super) load_error: Option<ApiTokenError>,
    pub(super) name: String,
    pub(super) selected_abilities: BTreeSet<String>,
    pub(super) expires_in_days: u32,
    pub(super) form_error: Option<ApiTokenError>,
    pub(super) newly_issued: Option<IssuedApiToken>,
    pub(super) confirm_revoke: Option<String>,
    pub(super) impersonating: bool,
    pub(super) issuance_paused_reason: Option<String>,
    pub(super) language: Language,
}

impl ApiTokensPage {
    pub fn new(service: SharedApiTokenService, abilities: Arc<[AbilityOption]>) -> Self {
        let choices = expiry_choices(service.max_expiry_days());
        let default_days = choices.first().copied().unwrap_or(7);
        let issuance_paused_reason = service.token_issuance_paused_reason().map(str::to_owned);
        Self {
            service,
            abilities,
            tokens: Vec::new(),
            load_error: None,
            name: String::new(),
            selected_abilities: BTreeSet::new(),
            expires_in_days: default_days,
            form_error: None,
            newly_issued: None,
            confirm_revoke: None,
            impersonating: false,
            issuance_paused_reason,
            language: Language::default(),
        }
    }

    /// 开启「暂停签发」模式并记录展示原因（空串 trim 后仍保持暂停语义，展示层回退默认本地化说明）。
    pub fn with_token_issuance_paused(mut self, reason: impl Into<String>) -> Self {
        self.issuance_paused_reason = Some(reason.into().trim().to_owned());
        self
    }

    /// 返回当前生效的暂停签发原因（`Some` 即表示处于暂停签发模式）。
    pub fn token_issuance_paused_reason(&self) -> Option<&str> {
        self.issuance_paused_reason
            .as_deref()
            .or_else(|| self.service.token_issuance_paused_reason())
    }

    async fn reload(&mut self, viewer: &Viewer) {
        match self.service.list(viewer).await {
            Ok(tokens) => {
                self.tokens = tokens;
                self.load_error = None;
            }
            Err(error) => {
                self.load_error = Some(error);
            }
        }
    }

    fn apply_update(&mut self, target: &str, value: &Value) {
        let field = target.strip_prefix("field:").unwrap_or(target);
        match field {
            "name" => {
                if let Some(text) = value.as_str() {
                    self.name = text.to_owned();
                }
            }
            "abilities" => {
                if let Some(items) = value.as_array() {
                    self.selected_abilities = items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect();
                }
            }
            "expires_in_days" => {
                if let Some(days) = parse_days(value) {
                    self.expires_in_days = days;
                }
            }
            _ => {}
        }
    }

    async fn handle_issue(&mut self, ctx: &mut EventCtx<'_>) {
        self.form_error = None;
        if self.token_issuance_paused_reason().is_some() {
            self.form_error = Some(ApiTokenError::IssuancePaused);
            return;
        }
        let viewer = ctx.viewer().clone();
        self.impersonating = viewer.impersonator().is_some();
        if self.impersonating {
            self.form_error = Some(ApiTokenError::ImpersonationForbidden);
            return;
        }
        let ordered_abilities = self.ordered_selected_abilities();
        let mut request = IssueApiTokenRequest {
            name: self.name.trim().to_owned(),
            abilities: ordered_abilities,
            expires_in_days: self.expires_in_days,
        };
        let max_days = self.service.max_expiry_days();
        if let Err(error) = validate_issue_request(&request, &self.abilities, max_days) {
            self.form_error = Some(error);
            return;
        }
        if self.abilities.is_empty() && request.abilities.is_empty() {
            request.abilities.push("*".to_owned());
        }
        match self.service.issue(&viewer, request).await {
            Ok(issued) => {
                self.newly_issued = Some(issued);
                self.name.clear();
                self.selected_abilities.clear();
                self.confirm_revoke = None;
                self.reload(&viewer).await;
                let message = crate::fly::i18n::text(&self.language, "fly-api-tokens-issued", &[]);
                ctx.notify("success", message);
            }
            Err(error) => {
                self.form_error = Some(error);
            }
        }
    }

    async fn handle_confirm_revoke(&mut self, id: String, ctx: &mut EventCtx<'_>) {
        self.form_error = None;
        let viewer = ctx.viewer().clone();
        match self.service.revoke(&viewer, &id).await {
            Ok(()) => {
                self.confirm_revoke = None;
                if self
                    .newly_issued
                    .as_ref()
                    .is_some_and(|issued| issued.summary.id == id)
                {
                    self.newly_issued = None;
                }
                self.reload(&viewer).await;
                let message = crate::fly::i18n::text(&self.language, "fly-api-tokens-revoked", &[]);
                ctx.notify("success", message);
            }
            Err(error) => {
                self.confirm_revoke = None;
                self.form_error = Some(error);
            }
        }
    }

    fn ordered_selected_abilities(&self) -> Vec<String> {
        let mut abilities: Vec<String> = self
            .abilities
            .iter()
            .filter(|option| self.selected_abilities.contains(&option.code))
            .map(|option| option.code.clone())
            .collect();
        for extra in &self.selected_abilities {
            if !abilities.contains(extra) {
                abilities.push(extra.clone());
            }
        }
        abilities
    }
}

impl LiveComponent for ApiTokensPage {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.language = ctx.language();
        let viewer = ctx.viewer().clone();
        if !viewer.is_authenticated() {
            let message = crate::fly::i18n::text(&self.language, "fly-api-tokens-signed-out", &[]);
            return Err(LiveError::forbidden(message));
        }
        self.impersonating = viewer.impersonator().is_some();
        self.newly_issued = None;
        self.confirm_revoke = None;
        self.form_error = None;
        self.reload(&viewer).await;
        Ok(())
    }

    fn title(&self) -> Option<String> {
        Some(crate::fly::i18n::text(
            &self.language,
            "fly-api-tokens-title",
            &[],
        ))
    }

    fn heading(&self) -> Option<String> {
        self.title()
    }

    fn subheading(&self) -> Option<String> {
        let key = if self.token_issuance_paused_reason().is_some() {
            "fly-api-tokens-subheading-paused"
        } else {
            "fly-api-tokens-subheading"
        };
        Some(crate::fly::i18n::text(&self.language, key, &[]))
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        match event.operation {
            ComponentOperation::Update { value } => {
                self.apply_update(&event.target, &value);
            }
            ComponentOperation::Call { params, .. } => match event.target.as_str() {
                ACTION_ISSUE => self.handle_issue(ctx).await,
                ACTION_DISMISS_TOKEN => {
                    self.newly_issued = None;
                }
                ACTION_ASK_REVOKE => {
                    self.form_error = None;
                    self.confirm_revoke = first_string_param(&params);
                }
                ACTION_CANCEL_REVOKE => {
                    self.confirm_revoke = None;
                }
                ACTION_CONFIRM_REVOKE => {
                    if let Some(id) = first_string_param(&params) {
                        self.handle_confirm_revoke(id, ctx).await;
                    }
                }
                ACTION_RETRY => {
                    let viewer = ctx.viewer().clone();
                    self.reload(&viewer).await;
                }
                _ => {}
            },
        }
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        render::page(self, &ctx, sink);
    }

    fn schema_state(&self) -> Value {
        Value::Null
    }

    fn styles(&self) -> Vec<Style> {
        vec![API_TOKENS_STYLE]
    }
}

fn parse_days(value: &Value) -> Option<u32> {
    match value {
        Value::Number(number) => number.as_u64().and_then(|days| u32::try_from(days).ok()),
        Value::String(text) => text.trim().parse::<u32>().ok(),
        _ => None,
    }
}

fn first_string_param(params: &[Value]) -> Option<String> {
    params
        .first()
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}
