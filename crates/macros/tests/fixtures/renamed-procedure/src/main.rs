use kxed_core::{AppCtx, AppErr};
use proc_runtime::procedure::{find, query, HttpMethod, Procedure};

#[query(name = "renamed.ping", public, get = "/renamed/ping")]
async fn renamed_ping(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(7)
}

fn main() {
    let descriptor = renamed_ping::descriptor();
    assert_eq!(descriptor.name, "renamed.ping");
    let route = descriptor.http.expect("REST route projected");
    assert_eq!(
        (route.method, route.path),
        (HttpMethod::Get, "/renamed/ping")
    );
    assert!(find("renamed.ping").is_some());
}

#[test]
fn renamed_dependency_owns_macro_expansion() {
    main();
}
