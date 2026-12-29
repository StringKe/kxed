use crate::code_shape::frontend_inline;
use crate::support;
use std::path::Path;

/// 基线里没有任何条目的虚构文件。
const NEW: &str = "crates/livecell/src/sdui/sample.rs";
/// 基线当前的条目数。清掉旧写法时一起调低，不能调高。
const CEILING: usize = 131;

fn flagged(lines: &[&str]) -> Vec<String> {
    frontend_inline::failures(Path::new(NEW), lines)
        .iter()
        .map(|failure| failure.split(':').nth(1).unwrap().to_owned())
        .collect()
}

#[test]
fn calls_reads_custom_properties_data_scripts_and_the_entry_pass() {
    let lines = [
        r#".attr("x-on:click", "close()")"#,
        r#".attr("x-bind:aria-expanded", "open === true ? 'a=b' : 'c'")"#,
        r#".attr("x-bind:hidden", "count >= 1 && count <= 3 && name != ''")"#,
        r#".attr("x-ref", PANEL_REF)"#,
        r#".directive("x-show", format!("active === {index}"))"#,
        r#".attr("style", format!("--kxed-fill:{fill}%;--kxed-rows:{rows}"))"#,
        r#"<div x-data="kxedFold()" x-transition:enter="kxed-fade" style="--kxed-gap:1">"#,
        r#"<script type="application/json" data-kx-hydrate>{json}</script>"#,
        r#"// .attr("x-on:click", "open = true")"#,
        r#"let style = self.width.style();"#,
        r#".attr("x-data", "{}")"#,
        r#"<div x-data="{}">"#,
        "#[cfg(test)]",
        "mod tests {",
        r#"    const BAD: &str = "<i x-on:click=\"open=false\"></i>";"#,
        "}",
    ];
    assert_eq!(flagged(&lines), Vec::<String>::new());
}

#[test]
fn assignments_computed_values_fixed_styles_and_scripts_are_rejected() {
    let lines = [
        r#".attr("x-on:click", "open = !open")"#,
        r#".alpine("x-on:click", format!("pick({index})"))"#,
        r#".attr("@keydown", "count++")"#,
        r#"<button x-on:click="total += 1">"#,
        r#"<div x-data={STATE}>"#,
        r#"<div style="margin:0">"#,
        r#"<div style={&style}>"#,
        r#".base_style(MONEY_STYLE)"#,
        r#".attr("onclick", "go()")"#,
        r#"buf.push_static(" style=\"color:red\"");"#,
        r#"<script>boot()</script>"#,
        r#".attr("#,
        r#"    "x-on:click","#,
        r#"    "$wire.$set('a', 1)","#,
        r#")"#,
        r#".attr("x-data", " { open: false }")"#,
        r#"<div x-data="{ open: false }">"#,
    ];
    assert_eq!(
        flagged(&lines),
        [
            "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "13", "16", "17"
        ]
    );
}

#[test]
fn every_scope_is_checked_and_every_exemption_exists() {
    let root = support::workspace_root();
    for scope in frontend_inline::SCOPES {
        assert!(root.join(scope).is_dir(), "{scope}");
        let path = format!("{scope}sample.rs");
        let lines = [r#".attr("x-on:click", "open = true")"#];
        assert_eq!(
            frontend_inline::failures(Path::new(&path), &lines).len(),
            1,
            "{scope}"
        );
    }
    for file in frontend_inline::EXEMPT {
        assert!(root.join(file).is_file(), "{file}");
    }
}

#[test]
fn a_baseline_entry_covers_one_occurrence_and_fails_once_unused() {
    let (path, snippet) = frontend_inline::BASELINE
        .lines()
        .next()
        .and_then(|entry| entry.split_once('\t'))
        .unwrap();
    let count = frontend_inline::BASELINE
        .lines()
        .filter(|entry| entry.split_once('\t') == Some((path, snippet)))
        .count();
    let own = |lines: &[&str]| frontend_inline::failures(Path::new(path), lines);
    let stale = |failure: &&String| failure.contains("nothing matches");
    let entries = frontend_inline::BASELINE
        .lines()
        .filter(|entry| entry.split_once('\t').is_some_and(|(file, _)| file == path))
        .count();
    assert_eq!(own(&[]).iter().filter(stale).count(), entries);
    let once = vec![snippet; count];
    assert_eq!(own(&once).iter().filter(stale).count(), entries - count);
    assert_eq!(own(&once).len(), entries - count);
    let again = vec![snippet; count + 1];
    assert_eq!(own(&again).len(), entries - count + 1);
}

#[test]
fn the_baseline_only_shrinks_and_names_existing_files() {
    let entries: Vec<&str> = frontend_inline::BASELINE.lines().collect();
    assert!(entries.len() <= CEILING, "{}", entries.len());
    for entry in entries {
        let (file, _) = entry.split_once('\t').expect(entry);
        assert!(support::workspace_root().join(file).is_file(), "{file}");
    }
}

#[test]
fn tests_and_other_trees_are_out_of_scope() {
    for path in [
        "crates/livecell/src/sdui/fields/tests/mod.rs",
        "crates/livecell/src/sdui/tests.rs",
        "crates/livecell/src/sdui/directive.rs",
        "crates/plugins/src/openapi/page.rs",
    ] {
        let lines = [r#".attr("x-on:click", "open = true")"#];
        assert!(
            frontend_inline::failures(Path::new(path), &lines).is_empty(),
            "{path}"
        );
    }
}
