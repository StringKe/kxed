//! 已登录本人核对密码或验证码的操作与登录共用一份失败退避：连续错 5 次先等待，验对清零。

use super::{
    NEW_PASSWORD, PASSWORD, boot_fly_with_identity, seed_staff, staff_config, test_keyring,
};
use crate::auth::{TOTP_STEP_SECONDS, TotpSecret};
use crate::identity::compat::UtcTimestamp;
use crate::identity::service::{IdentityHandle, IdentityService};
use crate::identity::store::MemoryIdentityStore;
use crate::identity::tests::SerialClock;
use crate::livecell::FlyIdentityService;
use kxed_core::http::StatusCode;
use kxed_livecell::Viewer;
use kxed_livecell::fly::account::{AccountError, AccountService};
use std::sync::Arc;
use std::time::Duration;

const WRONG: &str = "not-the-credential";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Op {
    ChangePassword,
    ConfirmPassword,
    BeginTotp,
    ConfirmTotp,
    DisableTotpPassword,
    /// 密码一直是对的，只错验证码：验密成功不得清零。
    DisableTotpCode,
    RegenerateRecoveryCodes,
}

const OPS: [Op; 7] = [
    Op::ChangePassword,
    Op::ConfirmPassword,
    Op::BeginTotp,
    Op::ConfirmTotp,
    Op::DisableTotpPassword,
    Op::DisableTotpCode,
    Op::RegenerateRecoveryCodes,
];

fn identity() -> IdentityHandle {
    let store = Arc::new(MemoryIdentityStore::new());
    IdentityHandle::new(IdentityService::new(store, staff_config(false), test_keyring()).unwrap())
}

fn step() -> i64 {
    UtcTimestamp::now()
        .as_unix_secs()
        .div_euclid(TOTP_STEP_SECONDS)
}

struct Staff {
    op: Op,
    service: FlyIdentityService,
    viewer: Viewer,
    totp: Option<TotpSecret>,
}

impl Staff {
    /// 备好 `op` 的前置状态：确认验证码要有待启用密钥，停用与重新生成要已启用两步验证。
    async fn ready_for(op: Op) -> Self {
        let handle = identity();
        let user = seed_staff(&handle, "staff_user", false).await;
        let service = FlyIdentityService::new(handle, "staff", None);
        let viewer = Viewer::authenticated(user.id.to_string());
        let mut totp = None;
        if !matches!(op, Op::ChangePassword | Op::ConfirmPassword | Op::BeginTotp) {
            let pending = service.begin_forced_totp(&viewer).await.unwrap();
            let secret = TotpSecret::from_base32(&pending.secret).unwrap();
            if op != Op::ConfirmTotp {
                let code = secret.code(step() - 1);
                service.confirm_totp(&viewer, &code).await.unwrap();
            }
            totp = Some(secret);
        }
        Self {
            op,
            service,
            viewer,
            totp,
        }
    }

    async fn submit(&self, right: bool) -> Result<(), AccountError> {
        let (service, viewer) = (&self.service, &self.viewer);
        let password = if right || self.op == Op::DisableTotpCode {
            PASSWORD
        } else {
            WRONG
        };
        let code = match &self.totp {
            Some(secret) if right || self.op == Op::DisableTotpPassword => secret.code(step()),
            _ => WRONG.to_owned(),
        };
        match self.op {
            Op::ChangePassword => {
                service
                    .change_password(viewer, password, NEW_PASSWORD)
                    .await
            }
            Op::ConfirmPassword => service.confirm_password(viewer, password).await,
            Op::BeginTotp => service.begin_totp(viewer, password).await.map(drop),
            Op::ConfirmTotp => service.confirm_totp(viewer, &code).await,
            Op::DisableTotpPassword | Op::DisableTotpCode => {
                service.disable_totp(viewer, password, &code).await
            }
            Op::RegenerateRecoveryCodes => service
                .regenerate_recovery_codes(viewer, &code)
                .await
                .map(drop),
        }
    }
}

#[tokio::test]
async fn five_wrong_credentials_make_the_right_one_and_login_wait() {
    let clock = SerialClock::lock().await;
    for op in OPS {
        let staff = Staff::ready_for(op).await;
        for attempt in 1..=5 {
            assert_eq!(
                staff.submit(false).await,
                Err(AccountError::InvalidCredentials),
                "{op:?} {attempt}"
            );
        }
        assert_eq!(
            staff.submit(true).await,
            Err(AccountError::RateLimited),
            "{op:?}"
        );
        let login = staff.service.login("staff_user", PASSWORD, None).await;
        assert_eq!(login.err(), Some(AccountError::RateLimited), "{op:?}");
        clock.advance(Duration::from_secs(3));
        assert_eq!(staff.submit(true).await, Ok(()), "{op:?}");
    }
}

#[tokio::test]
async fn passing_before_the_limit_clears_the_failures() {
    let _clock = SerialClock::lock().await;
    for op in OPS {
        let staff = Staff::ready_for(op).await;
        for _ in 0..4 {
            assert_eq!(
                staff.submit(false).await,
                Err(AccountError::InvalidCredentials),
                "{op:?}"
            );
        }
        assert_eq!(staff.submit(true).await, Ok(()), "{op:?}");
        let current = if op == Op::ChangePassword {
            NEW_PASSWORD
        } else {
            PASSWORD
        };
        for _ in 0..4 {
            assert_eq!(
                staff.service.confirm_password(&staff.viewer, WRONG).await,
                Err(AccountError::InvalidCredentials),
                "{op:?}"
            );
        }
        assert_eq!(
            staff.service.confirm_password(&staff.viewer, current).await,
            Ok(()),
            "{op:?}"
        );
    }
}

/// 账户页改密进入等待后与登录页一样是带 `Retry-After` 的 429，密码保持原样。
/// 时钟冻结：首次等待只有 2 秒，负载高时用真实时钟会在下一次提交前过期。
#[tokio::test]
async fn the_password_form_answers_429_while_waiting_and_keeps_the_password() {
    let _clock = SerialClock::lock().await;
    let handle = identity();
    let user = seed_staff(&handle, "staff_user", false).await;
    let stamp = user.security_stamp;
    let (mut running, mut browser) = boot_fly_with_identity(handle.clone()).await;
    let page = browser.get("/account/login").await;
    let signed = browser
        .post(
            "/account/login",
            &page.csrf(),
            &[("username", "staff_user"), ("password", PASSWORD)],
        )
        .await;
    assert_eq!(signed.status, StatusCode::SEE_OTHER);
    let csrf = browser.get("/account/profile").await.csrf();
    let form = |current| {
        [
            ("current_password", current),
            ("password", NEW_PASSWORD),
            ("password_confirmation", NEW_PASSWORD),
        ]
    };
    for attempt in 1..=5 {
        let refused = browser.post("/account/password", &csrf, &form(WRONG)).await;
        assert_eq!(refused.status, StatusCode::UNAUTHORIZED, "{attempt}");
    }
    let limited = browser
        .post("/account/password", &csrf, &form(PASSWORD))
        .await;
    assert_eq!(limited.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(limited.retry_after.as_deref(), Some("30"));
    let stored = handle.store().find_user_by_id(user.id).await.unwrap();
    assert_eq!(stored.unwrap().security_stamp, stamp);
    running.shutdown().await.unwrap();
}
