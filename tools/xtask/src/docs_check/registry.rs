//! `docs-check` 通过时打印的规则清单。每条写明判定与实现它的规则模块，`rule_tables` 核对这里登记的模块
//! 与目录下的规则模块一一对应，打印出的清单因此不会漏掉或多出规则。

pub struct Rule {
    pub modules: &'static [&'static str],
    pub text: &'static str,
}

pub const RULES: &[Rule] = &[
    Rule {
        modules: &["layout.rs"],
        text: "docs/LAYOUT.md matches the tree",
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
        text: "the README patch table covers the root manifest",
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
        modules: &["upgrading_links.rs"],
        text: "an UPGRADING section whose prose mentions a removed API name links the section with its current form, and only that section writes it in a migration column",
    },
    Rule {
        modules: &["upgrading_duplicates.rs"],
        text: "no UPGRADING section has two migration rows that change the same removed API name with the same migration cell",
    },
    Rule {
        modules: &["patch_markers.rs"],
        text: "third_party/README.md lists exactly the crates that reference the patch marker",
    },
    Rule {
        modules: &["licenses.rs"],
        text: "every third_party copy and every assets/vendor directory carries a license text",
    },
    Rule {
        modules: &["snippets.rs"],
        text: "Rust blocks in docs/*.md (except FLY-GUIDE and UPGRADING) and in crate-directory Markdown are doctest-wired or ignored with a reason",
    },
    Rule {
        modules: &["excerpts.rs"],
        text: "outside the history files, every non-comment line of a block marked 不编译：摘自 <path> appears in that file, whitespace aside",
    },
    Rule {
        modules: &["translations.rs"],
        text: "the English README, MODEL and guide pages match their originals, with no orphan translation",
    },
    Rule {
        modules: &["curl.rs"],
        text: "full-backend curl examples carry authorization",
    },
    Rule {
        modules: &["alerts.rs", "changelog.rs", "upgrading.rs", "upgrading_history.rs", "upgrading_trace.rs", "releasing.rs", "tools.rs", "metrics.rs", "codes.rs", "sources.rs"],
        text: "alert counts, tests and Kxed<Domain><Subject><State> alert names, upgrade links from breaking changes and from other CHANGELOG entries that ask applications to change code, CHANGELOG entries within 600 characters with no list marker mid-line and none repeated or contained whole in another entry of the same section, upgrade-section commits, including every later commit that also changed files outside docs/ and CHANGELOG.md and added table rows to the section (followed across section renames), the publish order table, the prerequisite table, metric names, DESIGN metric labels and error codes match the code",
    },
    Rule {
        modules: &["naming_exceptions.rs"],
        text: "every exception the naming rules read from tools/xtask/src/code_shape/naming/exceptions.rs has a row in the docs/NAMING.md exception table, and the switch state words NAMING lists match setters::STATES",
    },
    Rule {
        modules: &["doc_names.rs"],
        text: "standalone Markdown files are UPPER-KEBAB.md, verification records dated 2026-10-13 or later are <date>-<rev8>-<kind>.md and scripts are lowercase kebab-case",
    },
    Rule {
        modules: &["env_names.rs"],
        text: "compose host variables carry the config key name and production code reads only the bootstrap single-underscore KXED_ variables",
    },
    Rule {
        modules: &["config_names.rs"],
        text: "config keys in key tables use the fixed time, switch, rotation and table words of docs/NAMING.md section 5",
    },
    Rule {
        modules: &["code_names.rs", "metric_names.rs"],
        text: "error codes carry a domain word or a whitelist entry and end with a situation word listed in docs/NAMING.md section 6, and produced kxed_* metric names write in_flight, singular subjects, singular outcome suffixes, _limit for a limit and a plural noun rather than a state word or participle at the end of a gauge that is not a registered 1/0 switch",
    },
    Rule {
        modules: &["command_verbs.rs"],
        text: "command paths end with an action, single segments are built-in commands, and delete, purge, revoke, reset, fresh and refresh commands are destructive",
    },
    Rule {
        modules: &["commits.rs"],
        text: "cited commit hashes are in HEAD's history",
    },
    Rule {
        modules: &["cluster_keys.rs"],
        text: "the cluster_consistent keys in docs/CONFIGURATION.md match the config_section! and #[derive(ConfigSection)] registrations",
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
        text: "the docs/SCALING.md process-local table matches ProcessLocalSurface",
    },
    Rule {
        modules: &["prelude.rs"],
        text: "the docs/SPEC.md prelude table matches crates/kxed/src/prelude.rs",
    },
    Rule {
        modules: &["spec_modules.rs"],
        text: "the docs/SPEC.md root-path and module tables list every public name crates/kxed/src/lib.rs and plugins/ export",
    },
    Rule {
        modules: &["changelog_names.rs"],
        text: "facade type names and App:: methods in the CHANGELOG 新增 sections appear in docs/GLOSSARY.md or docs/SPEC.md",
    },
    Rule {
        modules: &["glossary_coverage.rs"],
        text: "every type and trait name that kxed::prelude, kxed::plugins, the kxed and kxed-core crate roots or the root lib.rs of a crate under plugins or capabilities exports with a pub use at the top level or in an inline pub mod appears in docs/GLOSSARY.md",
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
        text: "the package tables in plugins/README.md link exactly the packages under plugins",
    },
    Rule {
        modules: &["non_exhaustive.rs", "config_fields.rs"],
        text: "the non_exhaustive list in docs/DESIGN.md matches the public #[non_exhaustive] types, and public config structs with only public fields carry the attribute",
    },
    Rule {
        modules: &["enum_tables.rs"],
        text: "the docs/SPEC.md error table and the DESIGN session backend values match the enum variants",
    },
    Rule {
        modules: &["repetition.rs"],
        text: "no two prose paragraphs share 50 or more consecutive characters",
    },
    Rule {
        modules: &["ownership.rs"],
        text: "details registered in docs/README.md appear only in their owner document",
    },
    Rule {
        modules: &["paragraph_length.rs"],
        text: "paragraphs in docs/*.md, SECURITY.md, CONTRIBUTING.md, third_party/README.md, every Markdown file under capabilities and plugins and the READMEs under deploy, examples, crates and fuzz stay within 600 characters, table cells within 350 characters of prose",
    },
    Rule {
        modules: &["guide_pages.rs"],
        text: "docs/guide pages are numbered without gaps, listed in order by the index under their own titles with troubleshooting.md outside the numbered list, and follow the page structure",
    },
    Rule {
        modules: &["command_names.rs", "command_reserved.rs"],
        text: "command paths after ./app and cargo run --, the guide command tables and the SPEC destructive list match the command declarations, and the reserved command names in kxed-macros equal those in kxed-core with the facade spelling no reserved word",
    },
    Rule {
        modules: &["rule_tables.rs"],
        text: "this rule list and the rule tables in docs/README.md and CONTRIBUTING.md each cover exactly the rule modules under tools/xtask/src/docs_check",
    },
    Rule {
        modules: &["fault_matrix.rs"],
        text: "docs/FAULT-MATRIX.md cells are a PASS linking a docs/verification record and naming the revision it ran on, an UNKNOWN linking a docs/KNOWN-ISSUES.md row anchor, or 不适用, and a PASS fails once a case file named in its row's first column or in the cell changed after that revision",
    },
    Rule {
        modules: &["verification_unknowns.rs"],
        text: "in verification records dated 2026-10-13 or later the 未运行 table has a 状态 column, and every table row with an UNKNOWN, LEAK or 来源未定 cell links a docs/KNOWN-ISSUES.md row anchor, an unfixed FAIL row a row anchor or the record that fixed it, a FAIL -> PASS row names the fixing commit or links a later record or a row anchor, and an UNKNOWN -> PASS row links the record that reran it or a 复跑 or 补跑 section of its own; a record linked as that evidence is dated no earlier than the linking one",
    },
    Rule {
        modules: &["verification_index.rs", "verification_counts.rs"],
        text: "every record under docs/verification is linked from docs/verification/README.md, and every docs/FAULT-MATRIX.md link into docs/verification names a record that exists; no newer record passes a step named in the row's first column, unless a per-backend cell writes the linked run's revision and links a docs/KNOWN-ISSUES.md row",
    },
    Rule {
        modules: &["verification_claims.rs"],
        text: "the code identity in a verification record's 收口身份 row (without one, its 代码身份 and 代码 rows) and in the index's 代码身份 column (收口身份 first, then 代码身份, else the first commit hash, short or full), and every commit hash in a HEAD commit subject, is in HEAD's history; in records dated 2026-10-13 or later no cell starting with PASS names a FAIL without -> PASS",
    },
    Rule {
        modules: &["table_columns.rs"],
        text: "every Markdown table row outside code blocks has as many cells as its header, pipes in inline code and \\| not counted",
    },
    Rule {
        modules: &["doc_index.rs"],
        text: "every Markdown file directly under docs/ is linked from docs/README.md",
    },
    Rule {
        modules: &["known_issues.rs"],
        text: "every docs/KNOWN-ISSUES.md table row carries a unique <a id> row anchor that no heading anchor shares, and a paragraph, list item or table cell naming UNKNOWN outside the verification records and CHANGELOG links docs/KNOWN-ISSUES.md only through row anchors",
    },
];
