use super::non_exhaustive::{check_configs, Marked};

const PATH: &str = "plugins/demo/src/lib.rs";
const OTHER: &str = "plugins/other/src/lib.rs";
const OPEN: &str = "pub struct OpenConfig {\n    pub a: u8,\n}\n";

const CONFIGS: &str = r#"
#[derive(Deserialize)]
pub struct OpenConfig {
    /// 说明
    #[serde(with = "humantime_serde")]
    pub timeout: Duration,
    #[cfg(feature = "extra")]
    pub routes: BTreeMap<
        String,
        Vec<String>,
    >,
    pub hook: Option<fn(u32) -> u32>,
}

#[derive(Deserialize)]
#[non_exhaustive]
pub struct SealedConfig {
    pub enabled: bool,
}

pub struct PrivateConfig {
    pub url: String,
    key: String,
}

pub struct CrateConfig {
    pub(crate) disks: Vec<String>,
}

pub struct EmptyConfig {}

pub struct TupleConfig(pub u32, pub String);

pub struct HiddenTupleConfig(pub u32, String);

pub struct GenericConfig<T: Fn(u32) -> u32>
where
    T: Send + Fn(u8),
{
    pub hook: T,
}

pub struct CommentedConfig { // 行尾注释
    #[serde(rename = "https://example.com")] // 行尾注释
    pub url: String,
    secret: String,
}

pub struct InlineConfig { pub port: u16 }

pub struct OpenSettings {
    pub enabled: bool,
}
"#;

const COLLECTED: [&str; 4] = ["GenericConfig", "InlineConfig", "OpenConfig", "TupleConfig"];

fn scanned() -> Marked {
    let mut marked = Marked::default();
    marked.scan(PATH, CONFIGS);
    marked
}

fn exempt_all(reason: &'static str) -> Vec<(&'static str, &'static str, &'static str)> {
    COLLECTED.iter().map(|name| (PATH, *name, reason)).collect()
}

#[test]
fn only_unmarked_config_structs_with_all_public_fields_are_collected() {
    let marked = scanned();
    let collected: Vec<(&str, usize)> = marked
        .configs
        .iter()
        .map(|(_, name, line)| (name.as_str(), *line))
        .collect();
    assert_eq!(
        collected,
        [
            ("GenericConfig", 36),
            ("InlineConfig", 49),
            ("OpenConfig", 3),
            ("TupleConfig", 32)
        ]
    );
    assert!(marked.structs.contains("SealedConfig"));
}

#[test]
fn an_unmarked_config_fails_unless_exempted() {
    let mut marked = Marked::default();
    marked.scan(PATH, OPEN);
    let failures = check_configs(&marked, &[]);
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(
        failures[0].starts_with(&format!(
            "{PATH}:1: `OpenConfig` has only public fields but no #[non_exhaustive]"
        )),
        "{failures:?}"
    );
    let exempt = [(PATH, "OpenConfig", "构造器按值接收，字段即公开合同")];
    assert_eq!(check_configs(&marked, &exempt), Vec::<String>::new());
}

#[test]
fn same_named_configs_in_two_files_are_reported_and_exempted_per_file() {
    let mut marked = scanned();
    marked.scan(OTHER, OPEN);
    let failures = check_configs(&marked, &exempt_all("理由"));
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(
        failures[0].starts_with(&format!("{OTHER}:1: `OpenConfig`")),
        "{failures:?}"
    );
}

#[test]
fn a_config_exemption_must_name_an_unmarked_config_with_public_fields_in_that_file() {
    let marked = scanned();
    let exempt = [
        (PATH, "OpenConfig", "理由"),
        (PATH, "SealedConfig", "理由"),
        (PATH, "PrivateConfig", "理由"),
        (OTHER, "TupleConfig", "理由"),
    ];
    let failures: Vec<String> = check_configs(&marked, &exempt)
        .into_iter()
        .filter(|failure| failure.contains("drop the exemption"))
        .collect();
    assert_eq!(failures.len(), 3, "{failures:?}");
}

#[test]
fn a_config_exemption_needs_a_reason() {
    let failures = check_configs(&scanned(), &exempt_all(" "));
    assert_eq!(failures.len(), 4, "{failures:?}");
    assert!(
        failures
            .iter()
            .all(|failure| failure.contains("without a reason")),
        "{failures:?}"
    );
}
