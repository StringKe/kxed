use super::super::*;
use crate::plugin::Plugin;

struct ProvidesInReady;

impl Plugin for ProvidesInReady {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        assert_eq!(ctx.phase(), PluginPhase::Start);
        let error = ctx.seal_http_pipeline().map(|_| ()).unwrap_err();
        assert!(matches!(
            error,
            PluginError::WrongPhase {
                expected: PluginPhase::Ready,
                ..
            }
        ));
        Ok(())
    }

    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        assert_eq!(ctx.phase(), PluginPhase::Ready);
        ctx.provide(7_u8).map(|_| ())
    }
}

#[tokio::test]
async fn provide_outside_start_fails_with_wrong_phase() {
    let mut manager = PluginManager::new();
    manager.register(ProvidesInReady).unwrap();
    let error = manager.boot().await.unwrap_err().to_string();
    assert!(
        error.contains("called provide during ready; it is only allowed during start"),
        "{error}"
    );
}
