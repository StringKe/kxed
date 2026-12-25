use super::super::spoke_access_and_sso_roles::test_spoke_sso;
use super::super::sso::send;
use crate::livecell::FlyAccounts;
use crate::livecell::fly::sso_stateless::{StatelessSsoClaims, now_unix};
use crate::proptest_support::Rng;
use kxed_core::http::{StatusCode, header};
use kxed_livecell::fly::PanelAccess;

#[tokio::test]
async fn account_profile_and_panel_agree_on_sso_display_name_and_identifier() {
    let sso = test_spoke_sso(62);
    let (mut running, router) = super::boot(&sso).await;
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let installed = accounts.installed().unwrap();
    let runtime = installed.stateless_sso.as_ref().unwrap();
    let mut rng = Rng::new(0xf4e9_8679);
    let now = now_unix().unwrap();
    for case in 0..24 {
        let name = format!("姓名{}", rng.ident(1, 16));
        let email = format!("{}@example.com", rng.ident(1, 16));
        let mut claims = StatelessSsoClaims::new("alice", now, now + 3600).with_tenant("alpha");
        let identifier = match case % 4 {
            0 | 1 => {
                claims = claims.with_email(email.as_str());
                email.as_str()
            }
            2 => {
                claims = claims.with_email("");
                "alice"
            }
            _ => "alice",
        };
        let display_name = match case % 3 {
            0 => {
                claims = claims.with_name(format!(" {name} "));
                name.as_str()
            }
            1 => {
                claims = claims.with_name("   ");
                identifier
            }
            _ => identifier,
        };
        let token = runtime.seal(&claims).unwrap();
        let viewer = accounts
            .verify_sso_cookie(&token)
            .await
            .unwrap()
            .to_viewer("user");
        let account = accounts.resolve_account_profile(&viewer).await.unwrap();
        let panel = accounts.profile(&viewer).await.unwrap();
        assert_eq!(panel.display_name.as_deref(), Some(display_name));
        let (status, _, _, html) = send(
            &router,
            "GET",
            "/account/profile",
            Some(&format!("kxed_sso={token}")),
            &[(header::HOST, "spoke.example.com")],
            String::new(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let field = html
            .split("<input ")
            .filter_map(|s| s.split_once('>'))
            .map(|(s, _)| s)
            .find(|s| s.contains("name=\"display_name\""))
            .unwrap();
        assert_eq!(
            (
                account.identifier(),
                account.display_name.as_str(),
                field.contains(&format!("value=\"{display_name}\""))
            ),
            (identifier, display_name, true),
            "case {case}, {field}"
        );
    }
    running.shutdown().await.unwrap();
}
