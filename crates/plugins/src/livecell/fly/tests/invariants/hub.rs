use super::super::spoke_access_and_sso_roles::{seal_sso_cookie, test_spoke_sso};
use super::super::sso::send;
use crate::livecell::FlyAccounts;
use crate::livecell::fly::sso_stateless::mesh_revocation::{
    MeshRevocationHook,
    RevocationVerdict::{Active, Unavailable},
};
use crate::proptest_support::Rng;
use kxed_core::http::{StatusCode, header};
use std::sync::Arc;

#[tokio::test]
async fn an_outage_preserves_the_ticket_and_the_same_page_recovers() {
    let sso = test_spoke_sso(47);
    let (mut running, router) = super::boot(&sso).await;
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let installed = accounts.installed().unwrap();
    let runtime = installed.stateless_sso.as_ref().unwrap();
    let mut rng = Rng::new(0x0bc2_d232);
    for case in 0..12 {
        let cookie = seal_sso_cookie(&sso, "alice", "alpha", &[&rng.ident(1, 12)]);
        let page = *rng.choose(&["/account/profile", "/account/sessions"]);
        let outages = rng.range(1, 4);
        for step in 0..=outages {
            let restored = step == outages;
            let verdict = if restored { Active } else { Unavailable };
            runtime.install_mesh_revocation_check(MeshRevocationHook(Arc::new(move |_| {
                Box::pin(async move { verdict })
            })));
            let (status, cookies, location, _) = send(
                &router,
                "GET",
                page,
                Some(&cookie),
                &[(header::HOST, "spoke.example.com")],
                String::new(),
            )
            .await;
            let expected = if restored {
                StatusCode::OK
            } else {
                StatusCode::SERVICE_UNAVAILABLE
            };
            assert_eq!(
                status, expected,
                "case {case}, step {step}, {page}, {location:?}"
            );
            assert!(location.is_none());
            assert!(!cookies.iter().any(|c| c.starts_with("kxed_sso=;")
                || (c.starts_with("kxed_sso=") && c.contains("Max-Age=0"))));
        }
    }
    running.shutdown().await.unwrap();
}
