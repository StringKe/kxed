//! 测试用的 OAuth 与 Passkey 验证器：是否通过只看测试约定的字段，其余请求内容一律不看。

use crate::identity::config::PasskeyRealmConfig;
use crate::identity::error::IdentityError;
use crate::identity::factors::{
    OAuthCallbackInput, OAuthProviderProfile, OAuthStartOutput, OAuthVerification, OAuthVerifier,
    PasskeyAccount, PasskeyCeremony, PasskeyLoginCheck, PasskeyRegistrationCheck, PasskeyVerifier,
    VerifiedPasskeyLogin, VerifiedPasskeyRegistration,
};
use crate::identity::types::{IssuedSession, LoginOutcome};
use kxed_core::auth::BoxFuture;
use serde_json::{Value, json};

/// 假提供商：授权码 `ok:<sub>` 或 `ok:<sub>:<可信邮箱>` 换得到身份，其余一律拒绝。
pub struct FakeOAuthVerifier;

impl OAuthVerifier for FakeOAuthVerifier {
    fn verify<'a>(
        &'a self,
        callback: &'a OAuthVerification,
    ) -> BoxFuture<'a, Result<OAuthProviderProfile, IdentityError>> {
        Box::pin(async move {
            assert!(!callback.authorization.code_verifier.is_empty());
            let Some(granted) = callback.code.strip_prefix("ok:") else {
                return Err(IdentityError::Unauthenticated("code rejected".to_owned()));
            };
            Ok(match granted.split_once(':') {
                Some((sub, email)) => callback.verified(sub).with_trusted_email(email),
                None => callback.verified(granted),
            })
        })
    }
}

/// 验证器登记时写下的公钥记录。
pub const VERIFIED_PASSKEY_JSON: &str = r#"{"key":"from-verifier"}"#;

/// 假验证器：`response.signature` 为 `valid` 才通过，计数取自 `response.counter`。
pub struct FakePasskeyVerifier;

impl PasskeyVerifier for FakePasskeyVerifier {
    fn start_registration(
        &self,
        _rp: &PasskeyRealmConfig,
        account: &PasskeyAccount,
    ) -> Result<PasskeyCeremony, IdentityError> {
        Ok(ceremony(&format!("register:{}", account.user_id)))
    }

    fn finish_registration(
        &self,
        _rp: &PasskeyRealmConfig,
        check: &PasskeyRegistrationCheck<'_>,
    ) -> Result<VerifiedPasskeyRegistration, IdentityError> {
        assert_eq!(check.state_json, format!("register:{}", check.user_id));
        let counter = signed_counter(check.credential)?;
        let raw_id = check.credential["rawId"].as_str().unwrap_or_default();
        let credential_id = crate::identity::factors::PasskeyFactor::decode_credential_id(raw_id)?;
        Ok(check
            .verified(&credential_id, VERIFIED_PASSKEY_JSON.to_owned(), counter)
            .with_transports(vec!["internal".to_owned()]))
    }

    fn start_login(&self, _rp: &PasskeyRealmConfig) -> Result<PasskeyCeremony, IdentityError> {
        Ok(ceremony("login"))
    }

    fn finish_login(
        &self,
        _rp: &PasskeyRealmConfig,
        check: &PasskeyLoginCheck<'_>,
    ) -> Result<VerifiedPasskeyLogin, IdentityError> {
        assert_eq!(check.state_json, "login");
        let counter = signed_counter(check.credential)?;
        Ok(check.verified(counter, check.passkey_json.to_owned()))
    }
}

fn ceremony(state: &str) -> PasskeyCeremony {
    PasskeyCeremony {
        options: json!({ "publicKey": { "challenge": "fake" } }),
        state_json: state.to_owned(),
    }
}

fn signed_counter(credential: &Value) -> Result<u32, IdentityError> {
    let response = &credential["response"];
    if response["signature"] != "valid" {
        return Err(IdentityError::Unauthenticated("bad signature".to_owned()));
    }
    Ok(response["counter"].as_u64().expect("fake counter") as u32)
}

/// [`FakePasskeyVerifier`] 会接受的响应。
pub fn signed_credential(raw_id: &str, counter: u32) -> Value {
    json!({
        "rawId": raw_id,
        "response": { "signature": "valid", "counter": counter },
    })
}

/// 带着发起时下发的 Cookie 回来的回调。
pub fn oauth_callback(start: OAuthStartOutput, code: &str) -> OAuthCallbackInput {
    OAuthCallbackInput {
        code: code.to_owned(),
        state: start.state,
        csrf_cookie_value: Some(start.csrf_cookie.value),
    }
}

/// 取出直接签发的会话；还停在挑战时报错。
pub fn authenticated(outcome: LoginOutcome) -> IssuedSession {
    match outcome {
        LoginOutcome::Authenticated(session) => session,
        LoginOutcome::Challenge {
            required_actions, ..
        } => panic!("unexpected challenge: {required_actions:?}"),
    }
}
