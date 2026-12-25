use super::*;
use kxed_core::ExposeSecret;

const PSK: &str = "boot-shared-secret-0123456789abcdef";
const REQUIRED: &str =
    "fabric.psk is required when Fabric binds or advertises a non-loopback address";

fn with_psk(psk: &str) -> Result<FabricSettings, FabricConfigError> {
    let psk = psk.to_owned();
    FabricSettings::from_vars(move |key| (key == "PSK").then(|| psk.clone()))
}

fn from_values(values: &[(&str, &str)]) -> Result<FabricSettings, FabricConfigError> {
    let values: HashMap<String, String> = values
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect();
    FabricSettings::from_vars(|key| values.get(key).cloned())
}

/// config source 与 boot 复核走同一条判据：下限按字节计，错误不回显密钥。
#[test]
fn a_psk_source_below_32_bytes_is_refused_without_echoing_it() {
    let short = "q".repeat(MIN_PSK_BYTES - 1);
    let error = with_psk(&short).unwrap_err().to_string();
    assert!(error.contains("at least 32 bytes"), "{error}");
    assert!(!error.contains(&short), "{error}");
    let valid = "fabric-boot-test-psk-0123456789ab";
    assert!(with_psk(valid).unwrap().psk.is_some());
    let weak = "q".repeat(MIN_PSK_BYTES);
    let err = with_psk(&weak).unwrap_err().to_string();
    assert!(err.contains("openssl rand -hex 32"), "{err}");
    assert!(
        with_psk("   ")
            .unwrap_err()
            .to_string()
            .contains("cannot be empty")
    );
}

/// 回环默认 key 是公开常量：任一端点离开回环（含通配 bind）而没有 PSK 时 fail-closed，错误不回显地址。
#[test]
fn a_non_loopback_endpoint_without_a_psk_fails_closed_without_echoing_it() {
    let cases: [&[(&str, &str)]; 3] = [
        &[("CLUSTER_BIND", "0.0.0.0:7900"), ("POD_IP", "10.0.1.8")],
        &[("GOSSIP_ADVERTISE", "10.0.0.1:7901")],
        &[("CLUSTER_ADVERTISE", "[2001:db8::7]:7900")],
    ];
    for values in cases {
        let error = from_values(values).unwrap_err().to_string();
        assert_eq!(error, REQUIRED);
        let mut with_psk = values.to_vec();
        with_psk.push(("PSK", PSK));
        assert!(from_values(&with_psk).is_ok(), "{values:?}");
    }
}

#[test]
fn every_loopback_form_runs_without_a_psk() {
    for (bind, advertise) in [
        ("127.0.0.1:7900", "127.0.0.2:7900"),
        ("[::1]:7900", "[::1]:7900"),
        ("[::ffff:127.0.0.1]:7900", "[::ffff:127.0.0.1]:7900"),
    ] {
        let config = from_values(&[
            ("CLUSTER_BIND", bind),
            ("GOSSIP_BIND", bind),
            ("CLUSTER_ADVERTISE", advertise),
            ("GOSSIP_ADVERTISE", advertise),
        ])
        .unwrap_or_else(|error| panic!("{bind}: {error}"));
        assert!(config.psk.is_none());
        config.validate_for_boot().unwrap();
    }
}

/// 直接填字段的 direct assembly 绕过 config source，boot 复核同一条规则。
#[test]
fn boot_validation_repeats_the_loopback_rule_for_direct_assembly() {
    let mut config = FabricSettings::with_ephemeral_ports().unwrap();
    config.gossip_advertise = "192.168.4.2:7901".parse().unwrap();
    assert_eq!(
        config.validate_for_boot().unwrap_err().to_string(),
        REQUIRED
    );
    config.psk = Some(FabricPsk::new(kxed_core::SecretString::from(PSK)));
    config.validate_for_boot().unwrap();
}

/// repository 路径：缺 PSK 同样 fail-closed；`.env` 提供的 PSK 满足要求，显式覆盖优先于 `.env`。
#[test]
fn repository_psk_follows_source_precedence_and_the_loopback_rule() {
    let wildcard = || {
        kxed_core::ConfigLoader::testing()
            .with_override("fabric.cluster.bind", "0.0.0.0:7900")
            .unwrap()
            .with_override("fabric.gossip.bind", "0.0.0.0:7901")
            .unwrap()
            .with_override("fabric.pod_ip", "10.0.1.8")
            .unwrap()
    };
    let error = FabricSettings::from_repository(&wildcard().load().unwrap()).unwrap_err();
    assert_eq!(error.to_string(), REQUIRED);

    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join(".env"),
        format!("KXED__FABRIC__PSK={PSK}\n"),
    )
    .unwrap();
    let from_dotenv = wildcard()
        .root(root.path())
        .read_dotenv(true)
        .load()
        .unwrap();
    let config = FabricSettings::from_repository(&from_dotenv).unwrap();
    assert_eq!(config.psk.unwrap().primary.expose_secret(), PSK);

    let overriding = format!("{PSK}-override");
    let repository = wildcard()
        .root(root.path())
        .read_dotenv(true)
        .with_override("fabric.psk", overriding.as_str())
        .unwrap()
        .load()
        .unwrap();
    let config = FabricSettings::from_repository(&repository).unwrap();
    assert_eq!(config.psk.unwrap().primary.expose_secret(), overriding);
}
