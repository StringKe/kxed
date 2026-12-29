//! `docs-check` 通过时打印的规则清单。每条写明判定与实现它的规则模块，`rule_tables` 核对这里登记的模块
//! 与目录下的规则模块一一对应，打印出的清单因此不会漏掉或多出规则。

pub struct Rule {
    pub modules: &'static [&'static str],
    pub text: &'static str,
}

pub const RULES: &[Rule] = &[
    Rule {
        modules: &["layout.rs"],
        text: "docs/maintainers/LAYOUT.md matches the tree",
    },
    Rule {
        modules: &["links.rs", "slug.rs", "code_paths.rs", "features.rs"],
        text: "Markdown links, anchors, repository paths and feature names resolve, and a cited line number falls on a non-blank line of the file",
    },
    Rule {
        modules: &["section_refs.rs"],
        text: "outside the history files, a 第 N 节 or section N reference after a Markdown link names the heading anchor in the link, and one after a plain document name points at a heading with that number",
    },
    Rule {
        modules: &["patches.rs"],
        text: "the root README contains no [patch.crates-io] block or repository git dependency in toml blocks, and the third_party/README.md patch table has a row for every patch in the root manifest",
    },
    Rule {
        modules: &["site_links.rs"],
        text: "the README contains no retired kxed.dev links and links every document by a repository path",
    },
    Rule {
        modules: &["patch_retirement.rs"],
        text: "no document outside the history files mentions a retired patch table, patch marker or removed renamed copy",
    },
    Rule {
        modules: &["removed_names.rs"],
        text: "outside the history files, no document, script, dashboard, config file, or comment or string literal of production Rust mentions a removed API name or a renamed internal name, and no rename table entry names a renamed name as its current form",
    },
    Rule {
        modules: &["code_identifiers.rs"],
        text: "Rust code outside comments and strings, tests included, uses no identifier-shaped internal name renamed in docs_check/renames/internal.rs and no identifier-shaped old name or Type::method old path from the public rename tables, and no comment or string literal of test Rust mentions any name or wording renamed in internal.rs",
    },
    Rule {
        modules: &["licenses.rs"],
        text: "every third_party copy and every assets/vendor directory carries a license text",
    },
    Rule {
        modules: &["snippets.rs"],
        text: "Rust blocks in the documentation manuals (except FLY-GUIDE) and in crate-directory Markdown are doctest-wired or ignored with a reason",
    },
    Rule {
        modules: &["hidden_lines.rs"],
        text: "no Rust block in any Markdown file carries a rustdoc hidden line, which plain Markdown renderers show as source",
    },
    Rule {
        modules: &["excerpts.rs"],
        text: "outside the history files, every non-comment line of a block marked 不编译：摘自 <path> appears in that file, whitespace aside",
    },
    Rule {
        modules: &["curl.rs"],
        text: "full-backend curl examples carry authorization",
    },
    Rule {
        modules: &[
            "alerts.rs",
            "releasing.rs",
            "tools.rs",
            "metrics.rs",
            "codes.rs",
            "sources.rs",
        ],
        text: "alert counts, tests and Kxed<Domain><Subject><State> alert names, the publish order table, the prerequisite table, metric names, DESIGN metric labels and error codes match the code",
    },
    Rule {
        modules: &["naming_exceptions.rs"],
        text: "every exception the naming rules read from tools/xtask/src/code_shape/naming/exceptions.rs has a row in the docs/maintainers/NAMING.md exception table, and the switch state words NAMING lists match setters::STATES",
    },
    Rule {
        modules: &["doc_names.rs"],
        text: "standalone Markdown files are UPPER-KEBAB.md and scripts are lowercase kebab-case",
    },
    Rule {
        modules: &["env_names.rs"],
        text: "compose host variables carry the config key name and production code reads only the bootstrap single-underscore KXED_ variables",
    },
    Rule {
        modules: &["config_names.rs"],
        text: "config keys in key tables use the fixed time, switch, rotation and table words of docs/maintainers/NAMING.md section 5",
    },
    Rule {
        modules: &["code_names.rs", "metric_names.rs"],
        text: "error codes carry a domain word or a whitelist entry and end with a situation word listed in docs/maintainers/NAMING.md section 6, and produced kxed_* metric names write in_flight, singular subjects, singular outcome suffixes, _limit for a limit and a plural noun rather than a state word or participle at the end of a gauge that is not a registered 1/0 switch",
    },
    Rule {
        modules: &["escape_hatch.rs"],
        text: "docs/guide Rust code blocks and examples handlers that take an escape hatch (http_router, Sse::new, Socket::relay, TcpService, UdpService, App::ws, WsRoutes, subscribe_topic) perform no business action (ctx.submit, ctx.resident, ctx.call, ctx.publish, ctx.rate_limiter, RateLimiter::check) in the same block or function body",
    },
    Rule {
        modules: &["command_verbs.rs"],
        text: "command paths end with an action, single segments are built-in commands, and delete, purge, revoke, reset, fresh and refresh commands are destructive",
    },
    Rule {
        modules: &["cluster_keys.rs"],
        text: "the cluster_consistent keys in docs/reference/CONFIGURATION.md match the config_section! and #[derive(ConfigSection)] registrations",
    },
    Rule {
        modules: &["config_keys.rs"],
        text: "config keys quoted in prose are listed in a key table or are a ConfigSection namespace",
    },
    Rule {
        modules: &["config_defaults.rs"],
        text: "a config key states the same default in every key table that lists it",
    },
    Rule {
        modules: &["process_local.rs"],
        text: "the docs/how-to/SCALING.md process-local table matches ProcessLocalSurface",
    },
    Rule {
        modules: &["prelude.rs"],
        text: "the docs/reference/SPEC.md prelude table matches crates/kxed/src/prelude.rs",
    },
    Rule {
        modules: &["spec_modules.rs"],
        text: "the docs/reference/SPEC.md root-path and module tables list every public name crates/kxed/src/lib.rs and plugins/ export",
    },
    Rule {
        modules: &["glossary_coverage.rs"],
        text: "every type and trait name that kxed::prelude, kxed::plugins, the kxed and kxed-core crate roots or the root lib.rs of a crate under crates/ exports with a pub use at the top level or in an inline pub mod appears in docs/reference/GLOSSARY.md",
    },
    Rule {
        modules: &["round_commands.rs"],
        text: "copies of the task-sql and task-kv round commands match tools/xtask/src/services/commands.rs",
    },
    Rule {
        modules: &["diagnostics.rs"],
        text: "quoted error texts are produced by a tests/ui snapshot or a Rust source line",
    },
    Rule {
        modules: &["fixtures.rs"],
        text: "tests/repo/README.md lists exactly the fixture consumers under tests/repo/fixtures",
    },
    Rule {
        modules: &["plugin_index.rs"],
        text: "the plugin tables in crates/plugins/docs/README.md list exactly the plugin modules under crates/plugins/src and the three Livecell layers",
    },
    Rule {
        modules: &["non_exhaustive.rs", "config_fields.rs"],
        text: "the non_exhaustive list in docs/concepts/DESIGN.md matches the public #[non_exhaustive] types, and public config structs with only public fields carry the attribute",
    },
    Rule {
        modules: &["enum_tables.rs"],
        text: "the docs/reference/SPEC.md error table and the DESIGN session backend values match the enum variants",
    },
    Rule {
        modules: &["repetition.rs"],
        text: "no two prose paragraphs share 50 or more consecutive characters",
    },
    Rule {
        modules: &["ownership.rs"],
        text: "details registered in docs/maintainers/WRITING.md appear only in their owner document",
    },
    Rule {
        modules: &["paragraph_length.rs"],
        text: "paragraphs in the documentation manuals, SECURITY.md, CONTRIBUTING.md, third_party/README.md, every Markdown file under crates, benchmark and tools and the READMEs under deploy, examples, fuzz and tests stay within 530 characters, table cells within 280 characters of prose",
    },
    Rule {
        modules: &["guide_pages.rs"],
        text: "docs/guide pages are numbered without gaps, listed by the index under their own titles with troubleshooting.md last and outside the numbered list, and follow the page structure",
    },
    Rule {
        modules: &["command_names.rs", "command_reserved.rs"],
        text: "command paths after ./app and cargo run --, the guide command tables and the SPEC destructive list match the command declarations, and the reserved command names in kxed-macros equal those in kxed-core with the facade spelling no reserved word",
    },
    Rule {
        modules: &["rule_globs.rs"],
        text: "every frontmatter paths glob in .claude/rules/*.md matches at least one tracked file",
    },
    Rule {
        modules: &["rule_tables.rs"],
        text: "this rule list and the rule table in docs/maintainers/WRITING.md each cover exactly the rule modules under tools/xtask/src/docs_check",
    },
    Rule {
        modules: &["table_columns.rs"],
        text: "every Markdown table row outside code blocks has as many cells as its header, pipes in inline code and \\| not counted",
    },
    Rule {
        modules: &["doc_index.rs"],
        text: "every manual has an index linked from docs/README.md and indexes its chapters",
    },
    Rule {
        modules: &["published_docs.rs"],
        text: "published repository documents and the root README name no external framework used for comparison, and their plain or text code blocks hold no ASCII connector lines (draw them as mermaid)",
    },
    Rule {
        modules: &["guide_names.rs"],
        text: "the agent-facing capability documents and kxed skills exist, the type, method and macro names they quote have a public definition in the sources, and the manual paths they quote exist",
    },
    Rule {
        modules: &["cli_catalog.rs"],
        text: "every document path the ai docs command prints from crates/kxed/src/app/cli/builtin/ai/docs/catalog.rs exists",
    },
];
