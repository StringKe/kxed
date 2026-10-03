use super::*;
use crate::config::boot::is_public;

fn with_psk(psk: &str) -> Result<FabricConfig, ConfigError> {
    let psk = psk.to_owned();
    FabricConfig::from_vars(move |key| (key == "PSK").then(|| psk.clone()))
}

/// config source 与 boot 复核走同一条判据：下限按字节计，错误不回显密钥。
#[test]
fn a_psk_source_below_32_bytes_is_refused_without_echoing_it() {
    let short = "q".repeat(MIN_PSK_BYTES - 1);
    let error = with_psk(&short).unwrap_err().to_string();
    assert!(error.contains("at least 32 bytes"), "{error}");
    assert!(!error.contains(&short), "{error}");
    assert!(with_psk(&"q".repeat(MIN_PSK_BYTES)).unwrap().psk.is_some());
    assert!(with_psk("   ")
        .unwrap_err()
        .to_string()
        .contains("cannot be empty"));
}

#[test]
fn only_globally_routable_addresses_count_as_public() {
    for private in [
        "127.0.0.1",
        "10.1.2.3",
        "172.16.0.1",
        "192.168.1.1",
        "169.254.1.1",
        "100.64.0.1",
        "0.0.0.0",
        "::1",
        "::",
        "fd00::1",
        "fe80::1",
        "::ffff:10.0.0.1",
    ] {
        assert!(!is_public(private.parse().unwrap()), "{private}");
    }
    for public in [
        "8.8.8.8",
        "100.128.0.1",
        "2001:4860::8888",
        "::ffff:1.1.1.1",
    ] {
        assert!(is_public(public.parse().unwrap()), "{public}");
    }
}

#[test]
fn a_wildcard_bind_with_a_public_advertise_reports_only_the_advertise() {
    let mut config = FabricConfig::from_vars(|_| None).unwrap();
    assert!(config.public_endpoints().is_empty());
    config.cluster_bind = "0.0.0.0:7900".parse().unwrap();
    config.cluster_advertise = "203.0.113.10:7900".parse().unwrap();
    assert_eq!(
        config.public_endpoints(),
        vec![("cluster advertise", config.cluster_advertise)]
    );
}
