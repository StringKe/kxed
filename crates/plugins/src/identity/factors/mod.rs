//! 认证因子端到端实现：Password/PIN、TOTP/恢复码、Passkey（WebAuthn）、OTP、OAuth/Telegram 与 PAT/API Key。

pub mod api_key;
pub mod oauth;
#[cfg(feature = "auth-oauth")]
mod oauth_client_verifier;
mod oauth_verifier;
pub mod otp;
pub mod passkey;
pub mod passkey_store;
mod passkey_verifier;
pub mod password;
pub mod totp;
#[cfg(feature = "auth-passkey")]
mod webauthn_verifier;

pub use api_key::{ApiKeyFactor, ApiKeyRateLimiter, validate_api_key_cidr};
#[cfg(feature = "auth-oauth")]
pub use oauth::TelegramVerifyInput;
pub use oauth::{
    ConsumedOAuthState, OAuthCallbackInput, OAuthFactor, OAuthLoginCsrfCookie, OAuthStartOutput,
};
#[cfg(feature = "auth-oauth")]
pub use oauth_client_verifier::OAuthClientVerifier;
pub use oauth_verifier::{
    OAuthProviderProfile, OAuthVerification, OAuthVerifier, SharedOAuthVerifier,
};
pub use otp::{OtpChallengeResult, OtpFactor, OtpPurpose};
pub use passkey::{
    PasskeyChallengeRecord, PasskeyFactor, PasskeyFinishLoginInput, PasskeyFinishRegisterInput,
    PasskeyStartOutput,
};
pub use passkey_store::IdentityPasskeyStore;
pub use passkey_verifier::{
    PasskeyAccount, PasskeyCeremony, PasskeyLoginCheck, PasskeyRegistrationCheck, PasskeyVerifier,
    SharedPasskeyVerifier, VerifiedPasskeyLogin, VerifiedPasskeyRegistration,
};
pub use password::{PasswordFactor, PasswordVerifyResult};
pub use totp::TotpFactor;
#[cfg(feature = "auth-passkey")]
pub use webauthn_verifier::WebauthnPasskeyVerifier;
