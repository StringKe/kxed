use kxed_core::testing::PluginHarness;
use std::path::Path;
use tempfile::TempDir;

/// 根目录下的 `templates/` 是模板目录，根目录本身放模板目录之外的文件。
pub struct Fixture {
    pub root: TempDir,
}

impl Fixture {
    pub fn new(templates: &[(&str, &str)]) -> Self {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("templates")).unwrap();
        let fixture = Self { root };
        for (name, source) in templates {
            fixture.write(name, source);
        }
        fixture
    }

    pub fn dir(&self) -> std::path::PathBuf {
        self.root.path().join("templates")
    }

    pub fn write(&self, name: &str, source: &str) {
        std::fs::write(self.dir().join(name), source).unwrap();
    }

    pub fn harness(&self) -> PluginHarness {
        harness_for(&self.dir())
    }
}

pub fn harness_for(dir: &Path) -> PluginHarness {
    PluginHarness::new().config_override("templates.dir", dir.to_str().unwrap())
}
