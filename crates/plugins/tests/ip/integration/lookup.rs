//! `ctx.ip_info(ip)`：按库的种类给出国家、地区与 ASN，库里没有的地址是 `None`，没有注册 plugin 时 500。

use crate::support::{serving, ASN, COUNTRY, ENTERPRISE};
use kxed_core::plugin::AppState;
use kxed_core::AppCtx;
use kxed_plugins::client_meta::{AppCtxIp, IpDatabase, IpInfo};

fn info(country: Option<&str>, region: Option<&str>, asn: Option<u32>) -> Option<IpInfo> {
    let mut info = IpInfo::default();
    info.country = country.map(str::to_owned);
    info.region = region.map(str::to_owned);
    info.asn = asn;
    Some(info)
}

#[tokio::test]
async fn an_enterprise_database_gives_country_region_and_asn() {
    let mut running = serving(ENTERPRISE).boot().await.unwrap();
    let ctx = AppCtx::new(running.app_state());
    let lookup = |ip: &str| ctx.ip_info(ip.parse().unwrap()).unwrap();
    assert_eq!(
        lookup("74.209.24.1"),
        info(Some("US"), Some("NY"), Some(14671))
    );
    assert_eq!(
        lookup("89.160.20.115"),
        info(Some("SE"), Some("E"), Some(29518))
    );
    assert_eq!(lookup("81.2.69.170"), info(Some("GB"), Some("ENG"), None));
    assert_eq!(
        lookup("2001:480:10::7"),
        info(Some("US"), Some("CA"), Some(22))
    );
    assert_eq!(
        lookup("::ffff:74.209.24.1"),
        lookup("74.209.24.1"),
        "a mapped IPv4 address finds the IPv4 record"
    );
    assert_eq!(lookup("127.0.0.1"), None);
    assert_eq!(lookup("10.1.2.3"), None);
    let database = running.require_state::<IpDatabase>().unwrap();
    assert_eq!(database.database_type(), "GeoIP2-Enterprise");
    assert!(database.build_epoch() > 0);
    drop(database);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn country_and_asn_databases_fill_only_their_own_fields() {
    let mut country = serving(COUNTRY).boot().await.unwrap();
    let ctx = AppCtx::new(country.app_state());
    assert_eq!(
        ctx.ip_info("2.125.160.217".parse().unwrap()).unwrap(),
        info(Some("GB"), None, None)
    );
    country.shutdown().await.unwrap();
    let mut asn = serving(ASN).boot().await.unwrap();
    let ctx = AppCtx::new(asn.app_state());
    assert_eq!(
        ctx.ip_info("1.0.0.1".parse().unwrap()).unwrap(),
        info(None, None, Some(15169))
    );
    assert_eq!(
        ctx.ip_info("1.128.0.1".parse().unwrap()).unwrap(),
        info(None, None, Some(1221))
    );
    asn.shutdown().await.unwrap();
}

#[test]
fn a_context_without_the_plugin_reports_the_missing_state() {
    let error = AppCtx::new(AppState::default())
        .ip_info("1.0.0.1".parse().unwrap())
        .unwrap_err();
    assert_eq!(
        (error.status().as_u16(), error.code()),
        (500, Some("state_not_registered"))
    );
}
