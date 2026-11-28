//! `config/parts.toml`：长文档拆成的子页的地址短名。键是文档的仓库路径，其下每项是去掉序号的二级标题与它的小写英文短名。

use crate::config::is_slug;
use crate::library::DocPartNames;
use kxed::prelude::*;
use std::collections::{BTreeMap, HashSet};

#[derive(Deserialize, ConfigSection)]
#[config(check = check_parts)]
pub struct PartsConfig {
    pub names: BTreeMap<String, BTreeMap<String, String>>,
    /// 子页路径重定向映射（源地址 -> 现行地址），由 `legacy.rs` 执行 301 重定向。
    #[serde(default)]
    pub renamed: BTreeMap<String, String>,
}

impl PartsConfig {
    pub fn renamed(&self) -> impl Iterator<Item = (String, String)> + '_ {
        self.renamed
            .iter()
            .map(|(old, new)| (old.clone(), new.clone()))
    }

    pub fn doc_names(&self) -> DocPartNames {
        self.names
            .iter()
            .map(|(path, names)| {
                let names = names
                    .iter()
                    .map(|(heading, slug)| (heading.clone(), slug.clone()))
                    .collect();
                (path.clone(), names)
            })
            .collect()
    }
}

fn check_parts(config: &PartsConfig) -> Result<(), String> {
    for (path, names) in &config.names {
        let mut seen = HashSet::new();
        for (heading, slug) in names {
            if !is_slug(slug) {
                return Err(format!(
                    "names.{path}: the address of {heading} must be lowercase ASCII words joined by hyphens"
                ));
            }
            if !seen.insert(slug.as_str()) {
                return Err(format!("names.{path}: the address {slug} is used twice"));
            }
        }
    }
    for (old, new) in &config.renamed {
        if !old.starts_with("/docs/") || !new.starts_with("/docs/") || old == new {
            return Err(format!(
                "renamed: {old} -> {new} must move one /docs/ address to another"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{check_parts, PartsConfig};

    fn config(entries: &[(&str, &str)]) -> PartsConfig {
        let names = entries
            .iter()
            .map(|(heading, slug)| ((*heading).to_owned(), (*slug).to_owned()))
            .collect();
        PartsConfig {
            names: [("docs/SPEC.md".to_owned(), names)].into(),
            renamed: Default::default(),
        }
    }

    #[test]
    fn addresses_are_lowercase_words_and_unique_within_a_document() {
        assert!(check_parts(&config(&[
            ("产品定义", "product"),
            ("生命周期", "lifecycle")
        ]))
        .is_ok());
        assert!(check_parts(&config(&[("产品定义", "Product")])).is_err());
        assert!(check_parts(&config(&[("产品定义", "产品")])).is_err());
        let error =
            check_parts(&config(&[("产品定义", "same"), ("生命周期", "same")])).unwrap_err();
        assert!(error.contains("used twice"), "{error}");
    }

    #[test]
    fn registered_names_reach_the_library_by_document_path() {
        let names = config(&[("产品定义", "product")]).doc_names();
        assert_eq!(names["docs/SPEC.md"]["产品定义"], "product");
    }
}
