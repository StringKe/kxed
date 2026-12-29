//! 基于 `webauthn-rs` 的默认 [`PasskeyVerifier`]，Relying Party 取自 Realm 的 `passkey` 配置。

use super::passkey_verifier::{
    PasskeyAccount, PasskeyCeremony, PasskeyLoginCheck, PasskeyRegistrationCheck, PasskeyVerifier,
    VerifiedPasskeyLogin, VerifiedPasskeyRegistration,
};
use crate::auth::{PasskeyConfig, user_uuid_for_subject};
use crate::identity::config::PasskeyRealmConfig;
use crate::identity::error::IdentityError;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use webauthn_rs::prelude::{
    DiscoverableAuthentication, Passkey, PasskeyRegistration, PublicKeyCredential,
    RegisterPublicKeyCredential, Webauthn, WebauthnError,
};

/// 默认 Passkey 验证器，与 Fly 后台的 Passkey 使用同一种凭据记录。
#[derive(Clone, Copy, Debug, Default)]
pub struct WebauthnPasskeyVerifier;

impl PasskeyVerifier for WebauthnPasskeyVerifier {
    fn start_registration(
        &self,
        rp: &PasskeyRealmConfig,
        account: &PasskeyAccount,
    ) -> Result<PasskeyCeremony, IdentityError> {
        let existing = account.existing_credential_ids.clone();
        let (challenge, state) = webauthn(rp)?
            .start_passkey_registration(
                user_uuid_for_subject(&account.user_id.to_string()),
                &account.name,
                &account.name,
                (!existing.is_empty()).then_some(existing),
            )
            .map_err(start_failed)?;
        let mut ceremony = ceremony(&challenge, &state)?;
        // 登录只走可发现凭据，不存进验证器的 Passkey 登记了也登录不了。
        let selection = &mut ceremony.options["publicKey"]["authenticatorSelection"];
        selection["residentKey"] = json!("required");
        selection["requireResidentKey"] = json!(true);
        Ok(ceremony)
    }

    fn finish_registration(
        &self,
        rp: &PasskeyRealmConfig,
        check: &PasskeyRegistrationCheck<'_>,
    ) -> Result<VerifiedPasskeyRegistration, IdentityError> {
        let credential: RegisterPublicKeyCredential = parse_credential(check.credential)?;
        let state: PasskeyRegistration = parse_state(check.state_json)?;
        let passkey = webauthn(rp)?
            .finish_passkey_registration(&credential, &state)
            .map_err(rejected)?;
        let transports = serde_json::to_value(&credential.response.transports)
            .and_then(serde_json::from_value::<Option<Vec<String>>>)
            .ok()
            .flatten()
            .unwrap_or_default();
        // 注册时的计数由 webauthn-rs 记在 passkey_json 里并在登录时核对，这一列从 0 起。
        Ok(check
            .verified(passkey.cred_id(), to_json_string(&passkey)?, 0)
            .with_transports(transports))
    }

    fn start_login(&self, rp: &PasskeyRealmConfig) -> Result<PasskeyCeremony, IdentityError> {
        let (challenge, state) = webauthn(rp)?
            .start_discoverable_authentication()
            .map_err(start_failed)?;
        ceremony(&challenge, &state)
    }

    fn finish_login(
        &self,
        rp: &PasskeyRealmConfig,
        check: &PasskeyLoginCheck<'_>,
    ) -> Result<VerifiedPasskeyLogin, IdentityError> {
        let webauthn = webauthn(rp)?;
        let credential: PublicKeyCredential = parse_credential(check.credential)?;
        let state: DiscoverableAuthentication = parse_state(check.state_json)?;
        let mut passkey: Passkey = serde_json::from_str(check.passkey_json)
            .map_err(|_| IdentityError::Configuration("corrupt passkey record".to_owned()))?;
        let (owner, _) = webauthn
            .identify_discoverable_authentication(&credential)
            .map_err(rejected)?;
        if owner != user_uuid_for_subject(&check.user_id.to_string()) {
            return Err(rejected(WebauthnError::InvalidUserUniqueId));
        }
        let result = webauthn
            .finish_discoverable_authentication_v2(&credential, state, &passkey)
            .map_err(rejected)?;
        passkey.update_credential(&result);
        Ok(check.verified(result.counter(), to_json_string(&passkey)?))
    }
}

fn webauthn(rp: &PasskeyRealmConfig) -> Result<Webauthn, IdentityError> {
    let mut config = PasskeyConfig::new(&rp.rp_id, &rp.rp_origin);
    if let Some(name) = &rp.rp_name {
        config = config.with_rp_name(name);
    }
    config.allowed_origins.clone_from(&rp.allowed_origins);
    config
        .build_webauthn()
        .map_err(|err| IdentityError::Configuration(err.to_string()))
}

fn ceremony(
    options: &impl Serialize,
    state: &impl Serialize,
) -> Result<PasskeyCeremony, IdentityError> {
    Ok(PasskeyCeremony {
        options: serde_json::to_value(options)
            .map_err(|err| IdentityError::unavailable(err.to_string()))?,
        state_json: to_json_string(state)?,
    })
}

fn to_json_string(value: &impl Serialize) -> Result<String, IdentityError> {
    serde_json::to_string(value).map_err(|err| IdentityError::unavailable(err.to_string()))
}

fn parse_credential<T: DeserializeOwned>(credential: &Value) -> Result<T, IdentityError> {
    T::deserialize(credential)
        .map_err(|_| IdentityError::invalid_input("credential", "malformed WebAuthn response"))
}

fn parse_state<T: DeserializeOwned>(state_json: &str) -> Result<T, IdentityError> {
    serde_json::from_str(state_json).map_err(|_| IdentityError::InvalidChallenge)
}

fn start_failed(err: WebauthnError) -> IdentityError {
    IdentityError::unavailable(err.to_string())
}

fn rejected(err: WebauthnError) -> IdentityError {
    tracing::warn!(error = %err, "passkey verification failed");
    IdentityError::Unauthenticated("passkey verification failed".to_owned())
}
