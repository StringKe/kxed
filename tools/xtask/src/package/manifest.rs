use anyhow::{Context, Result};

pub(super) struct Package {
    pub(super) name: &'static str,
    pub(super) path: &'static str,
    pub(super) dependencies: &'static [&'static str],
}

pub(super) const PACKAGES: &[Package] = &[
    Package {
        name: "kxed-core",
        path: "crates/core",
        dependencies: &[],
    },
    Package {
        name: "kxed-fabric",
        path: "crates/fabric",
        dependencies: &["kxed-core"],
    },
    Package {
        name: "kxed-resident",
        path: "capabilities/resident",
        dependencies: &["kxed-core", "kxed-fabric", "kxed-macros"],
    },
    Package {
        name: "kxed-macros",
        path: "crates/macros",
        dependencies: &[],
    },
    Package {
        name: "kxed-task",
        path: "capabilities/task",
        dependencies: &["kxed-core", "kxed-macros"],
    },
    Package {
        name: "kxed-event",
        path: "capabilities/event",
        dependencies: &["kxed-core", "kxed-fabric", "kxed-macros"],
    },
    Package {
        name: "kxed-presence",
        path: "capabilities/presence",
        dependencies: &["kxed-core", "kxed-fabric"],
    },
    Package {
        name: "kxed-plugin-auth",
        path: "plugins/auth",
        dependencies: &["kxed-core", "kxed-plugin-session"],
    },
    Package {
        name: "kxed-plugin-authz",
        path: "plugins/authz",
        dependencies: &["kxed-core", "kxed-plugin-auth"],
    },
    Package {
        name: "kxed-plugin-cache",
        path: "plugins/cache",
        dependencies: &["kxed-core"],
    },
    Package {
        name: "kxed-plugin-redis",
        path: "plugins/redis",
        dependencies: &["kxed-core"],
    },
    Package {
        name: "kxed-plugin-seaorm-macros",
        path: "plugins/seaorm/macros",
        dependencies: &[],
    },
    Package {
        name: "kxed-plugin-seaorm",
        path: "plugins/seaorm",
        dependencies: &["kxed-core", "kxed-plugin-seaorm-macros"],
    },
    Package {
        name: "kxed-plugin-search",
        path: "plugins/search",
        dependencies: &[
            "kxed-core",
            "kxed-plugin-seaorm",
            "kxed-plugin-seaorm-macros",
        ],
    },
    Package {
        name: "kxed-plugin-security",
        path: "plugins/security",
        dependencies: &["kxed-core"],
    },
    Package {
        name: "kxed-plugin-session",
        path: "plugins/session",
        dependencies: &["kxed-core", "kxed-plugin-redis"],
    },
    Package {
        name: "kxed-livecell",
        path: "plugins/livecell/engine",
        dependencies: &[],
    },
    Package {
        name: "kxed-livecell-sdui",
        path: "plugins/livecell/sdui",
        dependencies: &["kxed-livecell"],
    },
    Package {
        name: "kxed-livecell-fly",
        path: "plugins/livecell/fly",
        dependencies: &["kxed-livecell", "kxed-livecell-sdui"],
    },
    Package {
        name: "kxed-plugin-livecell",
        path: "plugins/livecell/plugin",
        dependencies: &[
            "kxed-core",
            "kxed-livecell",
            "kxed-livecell-sdui",
            "kxed-livecell-fly",
            "kxed-plugin-auth",
            "kxed-plugin-authz",
            "kxed-plugin-session",
            "kxed-plugin-security",
        ],
    },
    Package {
        name: "kxed",
        path: "crates/kxed",
        dependencies: &[
            "kxed-core",
            "kxed-fabric",
            "kxed-resident",
            "kxed-task",
            "kxed-event",
            "kxed-presence",
            "kxed-macros",
            "kxed-plugin-auth",
            "kxed-plugin-authz",
            "kxed-plugin-cache",
            "kxed-plugin-redis",
            "kxed-plugin-seaorm",
            "kxed-plugin-seaorm-macros",
            "kxed-plugin-search",
            "kxed-plugin-security",
            "kxed-plugin-session",
            "kxed-livecell",
            "kxed-livecell-sdui",
            "kxed-plugin-livecell",
            "kxed-livecell-fly",
        ],
    },
];

pub(super) fn by_name(name: &str) -> Result<&'static Package> {
    PACKAGES
        .iter()
        .find(|package| package.name == name)
        .with_context(|| format!("unknown package dependency {name}"))
}
