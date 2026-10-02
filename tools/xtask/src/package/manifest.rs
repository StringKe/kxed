pub(super) struct Package {
    pub(super) name: &'static str,
    pub(super) path: &'static str,
}

const fn package(name: &'static str, path: &'static str) -> Package {
    Package { name, path }
}

pub(super) const PACKAGES: &[Package] = &[
    package("kxed-core", "crates/core"),
    package("kxed-fabric", "crates/fabric"),
    package("kxed-resident", "capabilities/resident"),
    package("kxed-macros", "crates/macros"),
    package("kxed-task", "capabilities/task"),
    package("kxed-event", "capabilities/event"),
    package("kxed-presence", "capabilities/presence"),
    package("kxed-plugin-auth", "plugins/auth"),
    package("kxed-plugin-authz", "plugins/authz"),
    package("kxed-plugin-cache", "plugins/cache"),
    package("kxed-plugin-redis", "plugins/redis"),
    package("kxed-plugin-seaorm-macros", "plugins/seaorm/macros"),
    package("kxed-plugin-seaorm", "plugins/seaorm"),
    package("kxed-plugin-search", "plugins/search"),
    package("kxed-plugin-security", "plugins/security"),
    package("kxed-plugin-session", "plugins/session"),
    package("kxed-livecell", "plugins/livecell/engine"),
    package("kxed-livecell-sdui", "plugins/livecell/sdui"),
    package("kxed-livecell-fly", "plugins/livecell/fly"),
    package("kxed-plugin-livecell", "plugins/livecell/plugin"),
    package("kxed", "crates/kxed"),
];
