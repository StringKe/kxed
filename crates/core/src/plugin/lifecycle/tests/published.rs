//! `declare` 里发布的值：预检的 probe 经 `PluginRegistry::published` 装入，start 的 probe 从 manager 的注册清单读出，
//! 两者按注册顺序是同一组；没有装入时为空。

use crate::plugin::{
    Plugin, PluginDeclaration, PluginManager, PluginRegistry, PluginResult, PluginRun,
    ProcessLocalProbe,
};
use crate::ConfigLoader;
use std::sync::{Arc, Mutex};

struct Tag(&'static str);

struct First;

impl Plugin for First {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.publish(Tag("first"));
    }
}

struct Second;

impl Plugin for Second {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.publish(Tag("second")).publish(2_u8);
    }
}

/// start 里读到的发布值，与预检的读法相同。
struct Reader(Arc<Mutex<Vec<&'static str>>>);

impl Plugin for Reader {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        *self.0.lock().unwrap() = tags(&ctx.process_local_probe()?);
        Ok(())
    }
}

fn tags(probe: &ProcessLocalProbe) -> Vec<&'static str> {
    probe.published::<Tag>().map(|tag| tag.0).collect()
}

#[test]
fn the_preflight_probe_reads_published_values_by_type_in_registration_order() {
    let mut registry = PluginRegistry::new();
    registry.register(First).register(Second);
    let probe = ProcessLocalProbe::new(ConfigLoader::testing().load().unwrap(), Vec::new());
    assert!(
        tags(&probe).is_empty(),
        "nothing is published without with_published"
    );
    let probe = probe.with_published(registry.published());
    assert_eq!(tags(&probe), ["first", "second"]);
    assert_eq!(probe.published::<u8>().copied().collect::<Vec<_>>(), [2]);
    assert_eq!(probe.published::<u16>().count(), 0);
}

#[tokio::test]
async fn start_reads_the_values_the_preflight_reads() {
    let mut registry = PluginRegistry::new();
    registry.register(First).register(Second);
    let config = ConfigLoader::testing().load().unwrap();
    let preflight =
        ProcessLocalProbe::new(config.clone(), Vec::new()).with_published(registry.published());

    let seen = Arc::new(Mutex::new(Vec::new()));
    let mut manager = PluginManager::new();
    manager.provide_framework_state(config).unwrap();
    manager.register(First).unwrap();
    manager.register(Second).unwrap();
    manager.register(Reader(seen.clone())).unwrap();
    manager.boot().await.unwrap();
    manager.shutdown().await.unwrap();
    assert_eq!(*seen.lock().unwrap(), tags(&preflight));
}
