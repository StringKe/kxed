use crate::manifest_check::version::{
    LAYER_ZERO_DIRS, ReleaseStage, active_stage_gate, check_version_against_gate,
};
use anyhow::{Context, Result, bail, ensure};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use toml::{Table, Value};

const CRATE_ROOTS: &[&str] = &["crates/"];
const SECTIONS: &[&str] = &["dependencies", "dev-dependencies", "build-dependencies"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedCrate {
    pub layer: usize,
    pub name: String,
    pub version: String,
    pub dir: PathBuf,
    pub is_layer_zero: bool,
}

pub struct PublishPlan {
    pub version: String,
    pub stage: ReleaseStage,
    pub prerelease: bool,
    pub crates: Vec<PlannedCrate>,
}

pub fn load(root: &Path) -> Result<PublishPlan> {
    let allowed_stage = active_stage_gate()?;
    load_with_gate(root, allowed_stage)
}

pub fn load_with_gate(root: &Path, allowed_stage: ReleaseStage) -> Result<PublishPlan> {
    let root_text =
        std::fs::read_to_string(root.join("Cargo.toml")).context("reading Cargo.toml")?;
    let root_table: Table = root_text
        .parse()
        .context("root Cargo.toml is not valid TOML")?;
    let version = root_table
        .get("workspace")
        .and_then(|ws| ws.get("package"))
        .and_then(|pkg| pkg.get("version"))
        .and_then(Value::as_str)
        .context("Cargo.toml omits [workspace.package] version")?
        .to_owned();
    let stage = check_version_against_gate(&version, allowed_stage)?;

    let mut crates = Vec::new();
    for (name, rel_dir) in LAYER_ZERO_DIRS {
        let dir = root.join(rel_dir);
        let manifest_path = dir.join("Cargo.toml");
        let table: Table = std::fs::read_to_string(&manifest_path)
            .with_context(|| format!("reading {}", manifest_path.display()))?
            .parse()
            .with_context(|| format!("parsing {}", manifest_path.display()))?;
        let pkg_version = table
            .get("package")
            .and_then(|p| p.get("version"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        ensure!(
            pkg_version == version,
            "{} version `{pkg_version}` does not match `{version}`",
            manifest_path.display()
        );
        crates.push(PlannedCrate {
            layer: 0,
            name: (*name).to_owned(),
            version: version.clone(),
            dir,
            is_layer_zero: true,
        });
    }

    let members = root_table
        .get("workspace")
        .and_then(|ws| ws.get("members"))
        .and_then(Value::as_array)
        .context("Cargo.toml omits [workspace] members")?;
    let mut workspace_manifests = Vec::new();
    for member in members.iter().filter_map(Value::as_str) {
        if !CRATE_ROOTS.iter().any(|prefix| member.starts_with(prefix)) {
            continue;
        }
        let dir = root.join(member);
        let manifest_path = dir.join("Cargo.toml");
        let text = std::fs::read_to_string(&manifest_path)
            .with_context(|| format!("reading {}", manifest_path.display()))?;
        workspace_manifests.push((dir, text));
    }
    crates.extend(compute_workspace_layers(&workspace_manifests, &version)?);
    Ok(PublishPlan {
        version,
        stage,
        prerelease: stage.is_prerelease(),
        crates,
    })
}

pub fn verify_tag(tag: &str, version: &str, allowed_stage: ReleaseStage) -> Result<ReleaseStage> {
    let stripped = tag.strip_prefix('v').with_context(|| {
        format!("release tag `{tag}` must start with `v` (expected `v{version}`)")
    })?;
    let stage = check_version_against_gate(stripped, allowed_stage)?;
    ensure!(
        stripped == version,
        "release tag `{tag}` does not match Cargo.toml version `{version}` (expected `v{version}`)"
    );
    Ok(stage)
}

pub(crate) fn compute_workspace_layers(
    manifests: &[(PathBuf, String)],
    version: &str,
) -> Result<Vec<PlannedCrate>> {
    let mut packages = Vec::new();
    for (dir, source) in manifests {
        let table: Table = source
            .parse()
            .with_context(|| format!("{}/Cargo.toml is not valid TOML", dir.display()))?;
        let Some(pkg) = table.get("package").and_then(Value::as_table) else {
            continue;
        };
        if pkg.get("publish") == Some(&Value::Boolean(false)) {
            continue;
        }
        let name = pkg
            .get("name")
            .and_then(Value::as_str)
            .with_context(|| format!("{}/Cargo.toml omits package.name", dir.display()))?
            .to_owned();
        packages.push((name, dir.clone(), declared_dependencies(&table)));
    }
    let names: BTreeSet<String> = packages.iter().map(|(n, _, _)| n.clone()).collect();
    let mut graph: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut dirs: BTreeMap<String, PathBuf> = BTreeMap::new();
    for (name, dir, deps) in packages {
        let internal = deps
            .into_iter()
            .filter(|dep| names.contains(dep) && *dep != name)
            .collect();
        dirs.insert(name.clone(), dir);
        graph.insert(name, internal);
    }
    let mut layers = BTreeMap::new();
    for name in graph.keys() {
        resolve_layer(name, &graph, &mut layers, &mut Vec::new())?;
    }
    let mut ordered: Vec<PlannedCrate> = layers
        .into_iter()
        .map(|(name, layer)| PlannedCrate {
            layer,
            dir: dirs.remove(&name).expect("dir registered"),
            name,
            version: version.to_owned(),
            is_layer_zero: false,
        })
        .collect();
    ordered.sort_by(|left, right| {
        left.layer
            .cmp(&right.layer)
            .then_with(|| left.name.cmp(&right.name))
    });
    Ok(ordered)
}

pub(crate) fn declared_dependencies(table: &Table) -> BTreeSet<String> {
    let mut scopes = vec![table];
    if let Some(targets) = table.get("target").and_then(Value::as_table) {
        scopes.extend(targets.values().filter_map(Value::as_table));
    }
    let mut names = BTreeSet::new();
    for scope in scopes {
        for section in SECTIONS {
            let Some(entries) = scope.get(*section).and_then(Value::as_table) else {
                continue;
            };
            for (key, value) in entries {
                let renamed = value.get("package").and_then(Value::as_str);
                names.insert(renamed.unwrap_or(key.as_str()).to_owned());
            }
        }
    }
    names
}

pub(crate) fn resolve_layer(
    name: &str,
    graph: &BTreeMap<String, BTreeSet<String>>,
    memo: &mut BTreeMap<String, usize>,
    visiting: &mut Vec<String>,
) -> Result<usize> {
    if let Some(&layer) = memo.get(name) {
        return Ok(layer);
    }
    if visiting.iter().any(|item| item == name) {
        bail!(
            "workspace dependency cycle: {} -> {name}",
            visiting.join(" -> ")
        );
    }
    visiting.push(name.to_owned());
    let mut layer = 1;
    for dep in graph.get(name).into_iter().flatten() {
        layer = layer.max(resolve_layer(dep, graph, memo, visiting)? + 1);
    }
    visiting.pop();
    memo.insert(name.to_owned(), layer);
    Ok(layer)
}

#[cfg(test)]
mod tests {
    use super::{compute_workspace_layers, verify_tag};
    use crate::manifest_check::version::ReleaseStage;
    use std::path::PathBuf;

    #[test]
    fn tag_guard_supports_three_tiers_and_blocks_beta_or_stable_when_locked_to_alpha() {
        assert_eq!(
            verify_tag("v0.0.1-alpha", "0.0.1-alpha", ReleaseStage::Alpha).unwrap(),
            ReleaseStage::Alpha
        );
        assert!(verify_tag("v0.0.1-beta", "0.0.1-beta", ReleaseStage::Alpha).is_err());
        assert!(verify_tag("v0.0.1", "0.0.1", ReleaseStage::Alpha).is_err());
        assert_eq!(
            verify_tag("v0.0.1-beta", "0.0.1-beta", ReleaseStage::Beta).unwrap(),
            ReleaseStage::Beta
        );
        assert_eq!(
            verify_tag("v0.0.1", "0.0.1", ReleaseStage::Stable).unwrap(),
            ReleaseStage::Stable
        );
        assert!(verify_tag("v0.0.2-alpha", "0.0.1-alpha", ReleaseStage::Alpha).is_err());
        assert!(verify_tag("v0.1.0", "0.1.0", ReleaseStage::Stable).is_err());
    }

    #[test]
    fn workspace_layers_order_dependencies_before_dependents() {
        let manifests = vec![
            (
                PathBuf::from("crates/kxed"),
                "[package]\nname = \"kxed\"\n[dependencies]\nkxed-core.workspace = true\n"
                    .to_owned(),
            ),
            (
                PathBuf::from("crates/core"),
                "[package]\nname = \"kxed-core\"\n[dependencies]\nkxed-macros.workspace = true\n"
                    .to_owned(),
            ),
            (
                PathBuf::from("crates/macros"),
                "[package]\nname = \"kxed-macros\"\n".to_owned(),
            ),
        ];
        let plan = compute_workspace_layers(&manifests, "0.0.1-alpha").unwrap();
        let summary: Vec<(&str, usize)> = plan.iter().map(|c| (c.name.as_str(), c.layer)).collect();
        assert_eq!(summary, [("kxed-macros", 1), ("kxed-core", 2), ("kxed", 3)]);
    }

    #[test]
    fn live_workspace_plan_includes_all_21_crates_with_layers_before_facade() {
        let root = crate::support::workspace_root();
        let plan = super::load(&root).unwrap();
        assert_eq!(plan.crates.len(), 21);
        let pos = |name: &str| {
            plan.crates
                .iter()
                .position(|c| c.name == name)
                .unwrap_or_else(|| panic!("missing {name} in publish plan"))
        };
        let facade = pos("kxed");
        assert_eq!(facade, plan.crates.len() - 1, "kxed must be published last");
        assert!(
            pos("kxed-view-core") < pos("kxed-view"),
            "kxed-view-core must be published before kxed-view"
        );
        assert!(
            pos("kxed-view-macros") < pos("kxed-view"),
            "kxed-view-macros must be published before kxed-view"
        );
        assert!(
            pos("kxed-view") < pos("kxed-livecell"),
            "kxed-view must be published before kxed-livecell"
        );
        for upstream in [
            "kxed-chitchat",
            "kxed-fred",
            "kxed-llrt",
            "kxed-sea-orm",
            "kxed-sea-orm-migration",
            "kxed-duration",
            "kxed-i18n",
            "kxed-utils",
            "kxed-view-core",
            "kxed-view-macros",
            "kxed-view",
            "kxed-macros",
            "kxed-core",
            "kxed-cli-ops",
            "kxed-web-site",
            "kxed-livecell",
            "kxed-runtime",
            "kxed-plugins",
            "kxed-ledger",
            "kxed-spreadsheet",
        ] {
            assert!(
                pos(upstream) < facade,
                "{upstream} must be published before kxed facade"
            );
        }
    }
}
