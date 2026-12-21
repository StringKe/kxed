//! 认证因子端到端实现：Password/PIN、TOTP/恢复码、Passkey（WebAuthn）、OTP、OAuth/Telegram 与 PAT/API Key。

pub mod api_key;
pub mod oauth;
pub mod otp;
pub mod passkey;
pub mod passkey_store;
pub mod password;
pub mod totp;

pub use api_key::{validate_api_key_cidr, ApiKeyFactor, ApiKeyRateLimiter};
pub use oauth::{
    OAuthCallbackInput, OAuthFactor, OAuthLoginCsrfCookie, OAuthProviderProfile, OAuthStartOutput,
    TelegramVerifyInput,
};
pub use otp::{OtpChallengeResult, OtpFactor, OtpPurpose};
pub use passkey::{
    PasskeyChallengeRecord, PasskeyFactor, PasskeyFinishLoginInput, PasskeyFinishRegisterInput,
    PasskeyStartLoginOutput, PasskeyStartRegisterOutput,
};
pub use passkey_store::IdentityPasskeyStore;
pub use password::{PasswordFactor, PasswordVerifyResult};
pub use totp::TotpFactor;
