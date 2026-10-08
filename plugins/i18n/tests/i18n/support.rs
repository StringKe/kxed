use kxed_core::testing::PluginHarness;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

/// `<root>/locales/<locale>/main.ftl`，根目录本身放目录树之外的文件。
pub struct Fixture {
    pub root: TempDir,
}

impl Fixture {
    pub fn new(catalogs: &[(&str, &str)]) -> Self {
        let root = tempfile::tempdir().unwrap();
        let fixture = Self { root };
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

    pub fn harness(&self) -> PluginHarness {
        harness_for(&self.dir())
    }
}

pub fn harness_for(dir: &Path) -> PluginHarness {
    PluginHarness::new().config_override("i18n.dir", dir.to_str().unwrap())
}
