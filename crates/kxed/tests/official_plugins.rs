#[cfg(feature = "auth")]
#[test]
fn auth_is_constructible_through_the_facade() {
    let _app = kxed::App::new().plugin(kxed::plugins::auth::AuthPlugin::new());
}

#[cfg(feature = "authz")]
#[test]
fn authz_is_constructible_through_the_facade() {
    let _app = kxed::App::new()
        .plugin(kxed::plugins::auth::AuthPlugin::new())
        .plugin(kxed::plugins::authz::AuthorizationPlugin::new());
}

#[cfg(feature = "cache")]
#[test]
fn cache_is_constructible_through_the_facade() {
    let _app = kxed::App::new().plugin(kxed::plugins::cache::CachePlugin::new());
}

#[cfg(feature = "livewire")]
#[test]
fn livewire_is_constructible_through_the_facade() {
    let plugin = kxed::plugins::livewire::LivewirePlugin::new()
        .page("/counter", Counter::default)
        .expect("register Livewire page");
    let _app = kxed::App::new().plugin(plugin);
}

#[cfg(feature = "livewire")]
#[derive(Default)]
struct Counter;

#[cfg(feature = "livewire")]
impl kxed::plugins::livewire::LiveComponent for Counter {
    fn event<'a>(
        &'a mut self,
        _event: kxed::plugins::livewire::ComponentEvent,
        _context: &'a mut kxed::plugins::livewire::EventContext<'_>,
    ) -> kxed::plugins::livewire::ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(
        &self,
        _context: kxed::plugins::livewire::RenderContext<'_>,
    ) -> kxed::plugins::livewire::Html {
        kxed::plugins::livewire::Html::trusted("<div>counter</div>")
    }
}

#[cfg(feature = "redis")]
#[test]
fn redis_is_constructible_through_the_facade() {
    let _app = kxed::App::new().plugin(kxed::plugins::redis::RedisPlugin::new());
}

#[cfg(feature = "security")]
#[test]
fn security_is_constructible_through_the_facade() {
    let _app = kxed::App::new().plugin(kxed::plugins::security::SecurityPlugin::new());
}

#[cfg(feature = "session-memory")]
#[test]
fn memory_session_is_constructible_through_the_facade() {
    let _app = kxed::App::new().plugin(kxed::plugins::session::SessionPlugin::new());
}

#[cfg(feature = "session-redis")]
#[test]
fn redis_session_is_constructible_through_the_facade() {
    let _app = kxed::App::new()
        .plugin(kxed::plugins::redis::RedisPlugin::new())
        .plugin(kxed::plugins::session::SessionPlugin::redis());
}

#[cfg(any(
    feature = "seaorm-postgres",
    feature = "seaorm-mysql",
    feature = "seaorm-sqlite"
))]
#[test]
fn seaorm_is_constructible_through_the_facade() {
    let _app = kxed::App::new().plugin(kxed::plugins::seaorm::SeaOrmPlugin::new());
}
