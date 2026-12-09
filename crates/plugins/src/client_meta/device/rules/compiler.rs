//! 有界安全正则编译、外部规则快照加载与捕获组模板展开。

use super::{
    brands, builtin, AppRuleSpec, BotRuleSpec, BrandGroupSpec, BrowserRuleSpec, DeviceRuleSpec,
    OsRuleSpec, RuleSnapshot,
};
use crate::client_meta::device::{DeviceError, DeviceKind};
use regex::{Captures, Regex, RegexBuilder};
use std::collections::BTreeMap;
use std::path::Path;

/// 规则快照允许的最大正则条目总数，防止恶意超大规则集耗尽内存或 CPU。
pub const MAX_TOTAL_RULES: usize = 20_000;
/// 单条正则表达式源码允许的最大字节数。
pub const MAX_REGEX_PATTERN_BYTES: usize = 2_048;
const REGEX_SIZE_LIMIT: usize = 256 * 1024;
const REGEX_DFA_SIZE_LIMIT: usize = 256 * 1024;

pub(crate) struct CompiledBotRule {
    pub(crate) regex: Regex,
    pub(crate) name: String,
}

pub(crate) struct CompiledAppRule {
    pub(crate) regex: Regex,
    pub(crate) name: String,
}

pub(crate) struct CompiledOsRule {
    pub(crate) regex: Regex,
    pub(crate) name: String,
    pub(crate) version: Option<String>,
}

pub(crate) struct CompiledBrowserRule {
    pub(crate) regex: Regex,
    pub(crate) name: String,
    pub(crate) version: Option<String>,
    pub(crate) engine: Option<String>,
}

pub(crate) struct CompiledDeviceRule {
    pub(crate) regex: Regex,
    pub(crate) brand: Option<String>,
    pub(crate) model: Option<String>,
    pub(crate) device: Option<DeviceKind>,
}

pub(crate) struct CompiledBrandGroup {
    pub(crate) brand: String,
    pub(crate) regex: Regex,
    pub(crate) device: Option<DeviceKind>,
    pub(crate) model: Option<String>,
    pub(crate) models: Vec<CompiledBrandModel>,
}

pub(crate) struct CompiledBrandModel {
    pub(crate) regex: Regex,
    pub(crate) model: String,
    pub(crate) device: Option<DeviceKind>,
}

/// 内存态只读预编译规则集，通过 `ArcSwap` 在多线程间无锁共享与原子替换。
pub(crate) struct CompiledRuleSet {
    pub(crate) version: Option<String>,
    pub(crate) bots: Vec<CompiledBotRule>,
    pub(crate) apps: Vec<CompiledAppRule>,
    pub(crate) oss: Vec<CompiledOsRule>,
    pub(crate) browsers: Vec<CompiledBrowserRule>,
    pub(crate) devices: Vec<CompiledDeviceRule>,
    pub(crate) brand_groups: Vec<CompiledBrandGroup>,
}

impl CompiledRuleSet {
    pub(crate) fn builtin() -> Self {
        Self {
            version: Some("builtin".to_owned()),
            bots: builtin::compile_bots(),
            apps: builtin::compile_apps(),
            oss: builtin::compile_oss(),
            browsers: builtin::compile_browsers(),
            devices: brands::compile_devices(),
            brand_groups: Vec::new(),
        }
    }

    pub(crate) fn from_json_bytes(
        bytes: &[u8],
        max_bytes: usize,
        builtin_fallback: bool,
    ) -> Result<Self, DeviceError> {
        if bytes.len() > max_bytes {
            return Err(DeviceError::InvalidRules(format!(
                "snapshot exceeds max_rules_bytes ({} > {max_bytes})",
                bytes.len()
            )));
        }
        let snapshot: RuleSnapshot = serde_json::from_slice(bytes)
            .map_err(|error| DeviceError::InvalidRules(format!("invalid JSON: {error}")))?;
        Self::from_snapshot(snapshot, builtin_fallback)
    }

    pub(crate) fn open_file(
        path: &Path,
        max_bytes: usize,
        builtin_fallback: bool,
    ) -> Result<Self, DeviceError> {
        let metadata = std::fs::metadata(path).map_err(|error| {
            DeviceError::RulesIo(format!("cannot stat {}: {error}", path.display()))
        })?;
        if metadata.len() > max_bytes as u64 {
            return Err(DeviceError::InvalidRules(format!(
                "{} exceeds max_rules_bytes ({} > {max_bytes})",
                path.display(),
                metadata.len()
            )));
        }
        let bytes = std::fs::read(path).map_err(|error| {
            DeviceError::RulesIo(format!("cannot read {}: {error}", path.display()))
        })?;
        Self::from_json_bytes(&bytes, max_bytes, builtin_fallback)
    }

    pub(crate) fn from_snapshot(
        snapshot: RuleSnapshot,
        builtin_fallback: bool,
    ) -> Result<Self, DeviceError> {
        let total = count_snapshot_rules(&snapshot);
        if total == 0 {
            return Err(DeviceError::InvalidRules(
                "snapshot contains no rules".to_owned(),
            ));
        }
        if total > MAX_TOTAL_RULES {
            return Err(DeviceError::InvalidRules(format!(
                "snapshot rule count {total} exceeds limit {MAX_TOTAL_RULES}"
            )));
        }
        let mut bots = compile_bots(&snapshot.bots)?;
        let mut apps = compile_apps(&snapshot.apps)?;
        let mut oss = compile_oss(&snapshot.oss)?;
        let mut browsers = compile_browsers(&snapshot.browsers)?;
        let mut devices = compile_devices(&snapshot.devices)?;
        let brand_groups = compile_brand_groups(&snapshot.brands)?;
        if builtin_fallback {
            let fallback = Self::builtin();
            bots.extend(fallback.bots);
            apps.extend(fallback.apps);
            oss.extend(fallback.oss);
            browsers.extend(fallback.browsers);
            devices.extend(fallback.devices);
        }
        Ok(Self {
            version: snapshot.version,
            bots,
            apps,
            oss,
            browsers,
            devices,
            brand_groups,
        })
    }

    pub(crate) fn rule_count(&self) -> usize {
        let brand_models: usize = self
            .brand_groups
            .iter()
            .map(|group| 1 + group.models.len())
            .sum();
        self.bots.len()
            + self.apps.len()
            + self.oss.len()
            + self.browsers.len()
            + self.devices.len()
            + brand_models
    }
}

fn count_snapshot_rules(snapshot: &RuleSnapshot) -> usize {
    let brand_rules: usize = snapshot
        .brands
        .values()
        .map(|group| 1 + group.models.len())
        .sum();
    snapshot.bots.len()
        + snapshot.apps.len()
        + snapshot.oss.len()
        + snapshot.browsers.len()
        + snapshot.devices.len()
        + brand_rules
}

pub(crate) fn compile_bounded_regex(pattern: &str) -> Result<Regex, DeviceError> {
    if pattern.is_empty() || pattern.len() > MAX_REGEX_PATTERN_BYTES {
        return Err(DeviceError::InvalidRules(format!(
            "regex pattern length {} must be in 1..={MAX_REGEX_PATTERN_BYTES}",
            pattern.len()
        )));
    }
    RegexBuilder::new(pattern)
        .size_limit(REGEX_SIZE_LIMIT)
        .dfa_size_limit(REGEX_DFA_SIZE_LIMIT)
        .build()
        .map_err(|error| DeviceError::InvalidRules(format!("invalid regex: {error}")))
}

pub(crate) fn compile_static_regex(pattern: &str) -> Regex {
    compile_bounded_regex(pattern).expect("builtin device regex must be valid")
}

/// 展开 Matomo 风格的 `$1`/`$2`/`$3` 捕获组模板；若无模板变量则原样返回。
pub(crate) fn expand_template(template: &str, captures: &Captures<'_>) -> String {
    if !template.contains('$') {
        return template.to_owned();
    }
    let mut out = String::with_capacity(template.len() + 8);
    let bytes = template.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'$' && index + 1 < bytes.len() && bytes[index + 1].is_ascii_digit() {
            let group = (bytes[index + 1] - b'0') as usize;
            if let Some(matched) = captures.get(group) {
                out.push_str(matched.as_str());
            }
            index += 2;
        } else {
            let ch = template[index..].chars().next().unwrap_or_default();
            out.push(ch);
            index += ch.len_utf8();
        }
    }
    out
}

fn compile_bots(specs: &[BotRuleSpec]) -> Result<Vec<CompiledBotRule>, DeviceError> {
    specs
        .iter()
        .map(|spec| {
            Ok(CompiledBotRule {
                regex: compile_bounded_regex(&spec.regex)?,
                name: spec.name.clone(),
            })
        })
        .collect()
}

fn compile_apps(specs: &[AppRuleSpec]) -> Result<Vec<CompiledAppRule>, DeviceError> {
    specs
        .iter()
        .map(|spec| {
            Ok(CompiledAppRule {
                regex: compile_bounded_regex(&spec.regex)?,
                name: spec.name.clone(),
            })
        })
        .collect()
}

fn compile_oss(specs: &[OsRuleSpec]) -> Result<Vec<CompiledOsRule>, DeviceError> {
    specs
        .iter()
        .map(|spec| {
            Ok(CompiledOsRule {
                regex: compile_bounded_regex(&spec.regex)?,
                name: spec.name.clone(),
                version: spec.version.clone(),
            })
        })
        .collect()
}

fn compile_browsers(specs: &[BrowserRuleSpec]) -> Result<Vec<CompiledBrowserRule>, DeviceError> {
    specs
        .iter()
        .map(|spec| {
            Ok(CompiledBrowserRule {
                regex: compile_bounded_regex(&spec.regex)?,
                name: spec.name.clone(),
                version: spec.version.clone(),
                engine: spec.engine.clone(),
            })
        })
        .collect()
}

fn compile_devices(specs: &[DeviceRuleSpec]) -> Result<Vec<CompiledDeviceRule>, DeviceError> {
    specs
        .iter()
        .map(|spec| {
            Ok(CompiledDeviceRule {
                regex: compile_bounded_regex(&spec.regex)?,
                brand: spec.brand.clone(),
                model: spec.model.clone(),
                device: spec.device,
            })
        })
        .collect()
}

fn compile_brand_groups(
    groups: &BTreeMap<String, BrandGroupSpec>,
) -> Result<Vec<CompiledBrandGroup>, DeviceError> {
    let mut compiled = Vec::with_capacity(groups.len());
    for (brand, spec) in groups {
        let models = spec
            .models
            .iter()
            .map(|item| {
                Ok(CompiledBrandModel {
                    regex: compile_bounded_regex(&item.regex)?,
                    model: item.model.clone(),
                    device: item.device,
                })
            })
            .collect::<Result<Vec<_>, DeviceError>>()?;
        compiled.push(CompiledBrandGroup {
            brand: brand.clone(),
            regex: compile_bounded_regex(&spec.regex)?,
            device: spec.device,
            model: spec.model.clone(),
            models,
        });
    }
    Ok(compiled)
}
