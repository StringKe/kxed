use kxed_core::check_registered_sections;
use kxed_core::plugin::{Plugin, PluginId, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::ConfigLoader;
use kxed_plugins::i18n::I18nPlugin;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

/// `<root>/locales/<locale>/main.ftl`，根目录本身放目录树之外的文件。
pub struct Fixture {
    pub root: TempDir,
    locales: Vec<String>,
}

impl Fixture {
    pub fn new(catalogs: &[(&str, &str)]) -> Self {
        let root = tempfile::tempdir().unwrap();
        let locales = catalogs
            .iter()
            .map(|(locale, _)| locale.to_string())
            .collect();
        let fixture = Self { root, locales };
        for (locale, source) in catalogs {
            let dir = fixture.dir().join(locale);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("main.ftl"), source).unwrap();
        }
        std::fs::create_dir_all(fixture.dir()).unwrap();
        fixture
    }

    pub fn standard() -> Self {
        Self::new(&[
            (
                "en",
                "greeting = Hello\nroom-not-found = Room { $room } does not exist",
            ),
            (
                "zh-CN",
                "greeting = 你好\nroom-not-found = 房间 { $room } 不存在",
            ),
        ])
    }

    pub fn dir(&self) -> PathBuf {
        self.root.path().join("locales")
    }

    /// `i18n.supported` 列出建了目录的全部语言。
    pub fn harness(&self) -> PluginHarness {
        harness_for(&self.dir()).config_override("i18n.supported", self.locales.clone())
    }
}

pub fn harness_for(dir: &Path) -> PluginHarness {
    PluginHarness::new().config_override("i18n.dir", dir.to_str().unwrap())
}

/// `config check` 对这个 plugin 做的两步：读取已认领的 section，再调注册实例的 `check_config`。
pub fn preflight(dir: &Path, supported: &[&str]) -> Result<(), String> {
    let config = ConfigLoader::testing()
        .with_override("i18n.dir", dir.to_str().unwrap())
        .and_then(|loader| loader.with_override("i18n.supported", supported))
        .and_then(|loader| loader.load())
        .unwrap();
    let registered = vec![PluginId::of::<I18nPlugin>()];
    if let Some(error) = check_registered_sections(&config, &registered)
        .into_iter()
        .next()
    {
        return Err(error.to_string());
    }
    I18nPlugin::new()
        .check_config(&ProcessLocalProbe::new(config, registered))
        .map_err(|error| error.to_string())
}

/// 同一份配置交给 harness 启动，返回启动失败的错误文本；失败必须与预检同为配置错误。
pub async fn boot_error(dir: &Path, supported: &[&str]) -> String {
    let error = harness_for(dir)
        .config_override("i18n.supported", supported)
        .plugin(I18nPlugin::new())
        .boot()
        .await
        .err()
        .expect("startup fails closed");
    assert!(error.is_configuration(), "{error}");
    error.to_string()
}
