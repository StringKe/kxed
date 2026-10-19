//! `with_operators` 登记的用户管理页开放范围在 `config check` 与 start 里用同一个判定核对：不必执行 `with_panels` 回调，
//! 空角色清单、不合规的名字、与租户角色同名和缺 `with_roles` 在两处给出同一条配置错误；能用的登记两处都放行。

use super::service::Directory;
use crate::{FlyAccountPlugin, FlyAccounts};
use kxed_core::plugin::{PluginRegistry, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::ConfigLoader;
use kxed_livecell_fly::account::{Operators, TenantRole, TenantRoles};
use kxed_plugin_auth::{AuthPlugin, MemoryAuthStore};
use kxed_plugin_session::SessionPlugin;
use std::sync::Arc;

struct Roles;

impl TenantRoles for Roles {
    const ROLES: &'static [TenantRole] = &[TenantRole::manager("admin"), TenantRole::new("member")];
}

fn accounts(operators: Operators<'static>, roles: bool) -> Arc<FlyAccounts> {
    let accounts = FlyAccounts::new("/account", "/admin", Directory::default()).unwrap();
    let accounts = match roles {
        true => accounts.with_roles::<Roles>(),
        false => accounts,
    };
    Arc::new(accounts.with_operators(operators))
}

fn auth(accounts: Arc<FlyAccounts>) -> AuthPlugin {
    AuthPlugin::new()
        .with_store(MemoryAuthStore::new(64).unwrap(), accounts)
        .with_sessions()
}

/// 与 host 的 `config check` 同样逐个取注册实例的 `check_config`。
fn preflight(accounts: Arc<FlyAccounts>) -> Result<(), String> {
    let mut registry = PluginRegistry::new();
    registry
        .register(SessionPlugin::new())
        .register(auth(accounts.clone()))
        .register(FlyAccountPlugin::new(accounts));
    let probe = ProcessLocalProbe::new(ConfigLoader::testing().load().unwrap(), Vec::new())
        .with_published(registry.published());
    let errors: Vec<String> = registry
        .check_config(&probe)
        .into_iter()
        .filter_map(|checked| checked.err().map(|error| error.to_string()))
        .collect();
    match errors.is_empty() {
        true => Ok(()),
        false => Err(errors.join("; ")),
    }
}

async fn boot(accounts: Arc<FlyAccounts>) -> Result<(), String> {
    let booted = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .plugin(SessionPlugin::new())
        .plugin(auth(accounts.clone()))
        .plugin(FlyAccountPlugin::new(accounts))
        .boot()
        .await;
    match booted {
        Ok(mut running) => {
            running.shutdown().await.unwrap();
            Ok(())
        }
        Err(error) => {
            assert!(error.is_configuration(), "{error}");
            Err(error.to_string())
        }
    }
}

#[tokio::test]
async fn unusable_operators_fail_the_config_check_and_the_boot_alike() {
    let cases: [(Operators<'static>, bool, &str); 4] = [
        (
            Operators {
                tenant: "ops",
                roles: &[],
            },
            true,
            "Operators.roles is empty",
        ),
        (
            Operators {
                tenant: "o/ps",
                roles: &["operator"],
            },
            true,
            "`o/ps`",
        ),
        (
            Operators {
                tenant: "ops",
                roles: &["admin"],
            },
            true,
            "operator role `admin` is also a TenantRoles role",
        ),
        (
            Operators {
                tenant: "ops",
                roles: &["operator"],
            },
            false,
            "with_operators needs with_roles",
        ),
    ];
    for (operators, roles, message) in cases {
        let expected = accounts(operators, roles).check_operators().unwrap_err();
        assert!(expected.contains(message), "{expected}");
        let checked =
            preflight(accounts(operators, roles)).expect_err("the config check rejects it");
        assert!(checked.contains(&expected), "{checked}");
        let booted = boot(accounts(operators, roles))
            .await
            .expect_err("the boot rejects it");
        assert!(booted.contains(&expected), "{booted}");
    }
    let usable = Operators {
        tenant: "ops",
        roles: &["operator"],
    };
    preflight(accounts(usable, true)).expect("usable operators pass the config check");
    boot(accounts(usable, true))
        .await
        .expect("usable operators boot");
}
