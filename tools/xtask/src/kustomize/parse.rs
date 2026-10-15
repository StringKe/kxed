use anyhow::{bail, Context, Result};
use std::fs;

pub fn run(paths: &[String]) -> Result<()> {
    if paths.is_empty() {
        bail!("kustomize-parse requires at least one path");
    }
    for path in paths {
        let source =
            fs::read_to_string(path).with_context(|| format!("could not read YAML file {path}"))?;
        super::parse_documents(&source, path)?;
    }
    Ok(())
}
