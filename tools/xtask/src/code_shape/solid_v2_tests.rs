use super::is_test_file;
use super::solid_v2::failures;
use std::path::Path;

#[test]
fn rejects_vite_plugin_solid_across_dependency_sections() {
    let lines = [
        "{",
        "  \"dependencies\": {",
        "    \"vite-plugin-solid\": \"^2.11.0\"",
        "  },",
        "  \"devDependencies\": {",
        "    \"vite-plugin-solid\": \"^2.11.0\"",
        "  },",
        "  \"peerDependencies\": {",
        "    \"vite-plugin-solid\": \"^2.11.0\"",
        "  },",
        "  \"optionalDependencies\": {",
        "    \"vite-plugin-solid\": \"^2.11.0\"",
        "  }",
        "}",
    ];
    let found = failures(Path::new("clients/solid/package.json"), &lines);
    assert_eq!(found.len(), 4, "{found:?}");
    assert!(found[0].contains(":3: dependencies forbids `vite-plugin-solid`"));
    assert!(found[1].contains(":6: devDependencies forbids `vite-plugin-solid`"));
    assert!(found[2].contains(":9: peerDependencies forbids `vite-plugin-solid`"));
    assert!(found[3].contains(":12: optionalDependencies forbids `vite-plugin-solid`"));
}

#[test]
fn rejects_non_v2_solid_js_and_web_versions_in_package_json() {
    let bad_versions = [
        "1.9.5",
        "^1.9.5",
        "~1.9.0",
        ">=1.9.0",
        "*",
        "latest",
        "next",
        "^2.0.0 || ^1.9.0",
        "2.",
        "",
    ];
    for version in bad_versions {
        let json = format!(
            "{{\n  \"dependencies\": {{\n    \"solid-js\": \"{version}\",\n    \"@solidjs/web\": \"{version}\"\n  }}\n}}"
        );
        let lines: Vec<_> = json.lines().collect();
        let found = failures(Path::new("web/package.json"), &lines);
        assert_eq!(found.len(), 2, "version `{version}`: {found:?}");
        assert!(found[0].contains("dependencies.solid-js"), "{found:?}");
        assert!(found[1].contains("dependencies.@solidjs/web"), "{found:?}");
    }
}

#[test]
fn accepts_valid_solid_v2_package_json_specifiers() {
    let lines = [
        "{",
        "  \"name\": \"@kxed/solid\",",
        "  \"dependencies\": {",
        "    \"solid-js\": \"^2.0.5\",",
        "    \"@solidjs/web\": \"~2.0.5\"",
        "  },",
        "  \"peerDependencies\": {",
        "    \"solid-js\": \">=2.0.0 <3.0.0\",",
        "    \"@solidjs/web\": \"2.0.0-beta.5\"",
        "  },",
        "  \"devDependencies\": {",
        "    \"@solidjs/vite-plugin\": \"^3.0.1\",",
        "    \"vite\": \"^8.4.4\"",
        "  }",
        "}",
    ];
    assert!(
        failures(Path::new("clients/solid/package.json"), &lines).is_empty(),
        "valid SolidJS v2 package.json should pass"
    );
}

#[test]
fn rejects_invalid_json_in_package_json() {
    let lines = ["{ \"dependencies\": {"];
    let found = failures(Path::new("web/package.json"), &lines);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("invalid JSON in package.json"));
}

#[test]
fn rejects_solid_js_jsx_import_source_in_tsconfig_variants() {
    let cases = [
        (
            "clients/solid/tsconfig.json",
            vec![
                "{",
                "  \"compilerOptions\": {",
                "    \"jsx\": \"preserve\",",
                "    \"jsxImportSource\": \"solid-js\",",
                "  },",
                "}",
            ],
            ":4:",
        ),
        (
            "clients/game/web/tsconfig.build.json",
            vec![
                "{",
                "  // comment before option",
                "  \"compilerOptions\": {",
                "    \"jsxImportSource\":",
                "      \"solid-js\"",
                "  }",
                "}",
            ],
            ":4:",
        ),
        (
            "examples/web/tsconfig.app.json",
            vec!["{\"compilerOptions\":{\"jsxImportSource\":\"solid-js/web\"}}"],
            ":1:",
        ),
    ];
    for (path, lines, expected_line) in cases {
        let found = failures(Path::new(path), &lines);
        assert_eq!(found.len(), 1, "{path}: {found:?}");
        assert!(found[0].contains(expected_line), "{path}: {found:?}");
        assert!(found[0].contains("\"@solidjs/web\""), "{path}: {found:?}");
    }
}

#[test]
fn accepts_v2_tsconfig_and_ignores_commented_jsx_import_source() {
    let lines = [
        "{",
        "  // \"jsxImportSource\": \"solid-js\",",
        "  /* \"jsxImportSource\": \"solid-js\" */",
        "  \"compilerOptions\": {",
        "    \"jsx\": \"preserve\",",
        "    \"jsxImportSource\": \"@solidjs/web\"",
        "  }",
        "}",
    ];
    assert!(failures(Path::new("clients/solid/tsconfig.json"), &lines).is_empty());

    let react_lines = [
        "{",
        "  \"compilerOptions\": {",
        "    \"jsxImportSource\": \"react\"",
        "  }",
        "}",
    ];
    assert!(failures(Path::new("examples/other/tsconfig.json"), &react_lines).is_empty());
}

#[test]
fn rejects_solid_v1_specifiers_in_js_and_ts_files() {
    let lines = [
        "import { render } from 'solid-js/web'",
        "export * from \"solid-js/store\"",
        "import solidPlugin from 'vite-plugin-solid'",
        "const external = ['solid-js', 'solid-js/web', \"solid-js/store\"]",
        "const dedupe = [\"vite-plugin-solid\", 'solid-js/web/storage']",
        "const fixture = `import { renderToStringAsync } from 'solid-js/web';`",
    ];
    for ext in ["ts", "tsx", "js", "jsx", "mjs", "mts", "cjs", "cts"] {
        let file = format!("clients/solid/src/sample.{ext}");
        let found = failures(Path::new(&file), &lines);
        assert_eq!(found.len(), 8, "{file}: {found:?}");
        assert!(found[0].contains(":1: forbids SolidJS 1.x specifier `solid-js/web`"));
        assert!(found[1].contains(":2: forbids SolidJS 1.x specifier `solid-js/store`"));
        assert!(found[2].contains(":3: forbids SolidJS 1.x specifier `vite-plugin-solid`"));
        assert!(found[3].contains(":4: forbids SolidJS 1.x specifier `solid-js/web`"));
        assert!(found[4].contains(":4: forbids SolidJS 1.x specifier `solid-js/store`"));
        assert!(found[5].contains(":5: forbids SolidJS 1.x specifier `solid-js/web`"));
        assert!(found[6].contains(":5: forbids SolidJS 1.x specifier `vite-plugin-solid`"));
        assert!(found[7].contains(":6: forbids SolidJS 1.x specifier `solid-js/web`"));
    }
}

#[test]
fn accepts_solid_v2_imports_comments_and_non_js_files() {
    let lines = [
        "// SolidJS v2 replaced 'solid-js/web', 'solid-js/store', and 'vite-plugin-solid'.",
        "/* Legacy paths: \"solid-js/web\" \"solid-js/store\" \"vite-plugin-solid\" */",
        "import { createSignal, createStore } from 'solid-js'",
        "import { render, renderToStream } from '@solidjs/web'",
        "import solidPlugin from '@solidjs/vite-plugin'",
        "const external = ['solid-js', '@solidjs/web']",
        "const url = 'https://solidjs.com/docs'",
    ];
    assert!(failures(Path::new("clients/solid/vite.config.ts"), &lines).is_empty());

    let rust_lines = ["const SAMPLE: &str = \"'solid-js/web'\";"];
    assert!(failures(Path::new("tools/xtask/src/example.rs"), &rust_lines).is_empty());
}

#[test]
fn recognizes_tsx_test_files_for_test_line_limit() {
    assert!(is_test_file(Path::new("clients/solid/src/ui.test.tsx")));
    assert!(is_test_file(Path::new("clients/solid/tests/ui.test.tsx")));
    assert!(is_test_file(Path::new(
        "crates/livecell/web/src/runtime/dom/__tests__/view-patcher-cases.mjs"
    )));
    assert!(!is_test_file(Path::new("clients/solid/src/ui.tsx")));
}
