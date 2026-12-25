use super::super::spoke_access_and_sso_roles::{seal_sso_cookie, test_spoke_sso};
use crate::livecell::{FlyAccounts, assembly::as_viewer};
use crate::proptest_support::Rng;
use kxed_core::audit::{Actor, current_actor};
use kxed_core::http::{HeaderMap, header};
use kxed_core::{AppCtx, AppErr};
use kxed_livecell::{LiveErrorKind, LivecellRuntime};
use kxed_runtime::procedure::{IdentityResolution, query};
use serde_json::{Value, json};

#[query(name = "lc.fly.identity_probe", public)]
async fn identity_probe(ctx: &AppCtx) -> Result<Value, AppErr> {
    let identity = ctx
        .request_context()
        .and_then(|req| req.identity())
        .ok_or_else(AppErr::unauthorized)?;
    Ok(json!([
        identity.guard().as_str(),
        identity.subject(),
        identity.tenant()
    ]))
}

#[tokio::test]
async fn verified_sso_drives_both_audit_and_procedures_until_revocation() {
    let sso = test_spoke_sso(95);
    let (mut running, _) = super::boot(&sso).await;
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let runtime = running.require_state::<LivecellRuntime>().unwrap();
    let runner = runtime.procedure_runner().unwrap();
    running.require_state::<IdentityResolution>().unwrap();
    let mut rng = Rng::new(0x2e1a_7f9b);
    for case in 0..32 {
        let subject = rng.ident(1, 24);
        let tenant = rng.ident(1, 24);
        let cookie = seal_sso_cookie(&sso, &subject, &tenant, &["viewer"]);
        let mut headers = HeaderMap::new();
        headers.insert(header::COOKIE, cookie.parse().unwrap());
        let claims = accounts.verify_sso_headers(&headers).await.unwrap();
        let viewer = claims.to_viewer("user");
        assert!(viewer.auth_session().is_none());
        for revoked in [false, true] {
            if revoked {
                accounts.notify_sso_user_revoked(&subject, claims.issued_at);
            }
            let actual = as_viewer(&runtime, &viewer, async {
                let reply = runner
                    .call(&viewer, "lc.fly.identity_probe", json!({}))
                    .await
                    .map_err(|err| err.kind());
                (current_actor(), reply)
            })
            .await;
            let expected = if revoked {
                (
                    Actor::anonymous("user").unwrap(),
                    Err(LiveErrorKind::Forbidden),
                )
            } else {
                (
                    Actor::new("user", subject.as_str()).unwrap(),
                    Ok(json!(["user", subject, tenant])),
                )
            };
            assert_eq!(actual, expected, "case {case}, revoked={revoked}");
        }
    }
    running.shutdown().await.unwrap();
}
