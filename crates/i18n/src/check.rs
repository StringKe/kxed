use crate::catalog::{join_errors, new_bundle};
use crate::format::fluent::take_rejection;
use crate::ftl::extract_messages;
use crate::Locale;
use fluent_bundle::concurrent::FluentBundle;
use fluent_bundle::FluentResource;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

/// 单条语法、读取或目录结构问题。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyntaxIssue {
    pub locale: Option<String>,
    pub file: Option<PathBuf>,
    pub message: String,
}

/// 某语种下单个消息键的缺失、多余或空值问题。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocaleKeyIssue {
    pub locale: Locale,
    pub key: String,
}

/// 跨语种占位符变量集（`{$var}`）不一致问题。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaceholderMismatch {
    pub locale: Locale,
    pub key: String,
    pub expected: BTreeSet<String>,
    pub actual: BTreeSet<String>,
}

/// Fluent 词库完整性检查报告，供 `./app i18n check` 与 CI 门禁消费。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct I18nIntegrityReport {
    pub dir: PathBuf,
    pub default_locale: Locale,
    pub supported: Vec<Locale>,
    pub checked_files: usize,
    pub baseline_keys: usize,
    pub syntax_errors: Vec<SyntaxIssue>,
    pub missing_keys: Vec<LocaleKeyIssue>,
    pub extra_keys: Vec<LocaleKeyIssue>,
    pub empty_values: Vec<LocaleKeyIssue>,
    pub placeholder_mismatches: Vec<PlaceholderMismatch>,
}

impl I18nIntegrityReport {
    /// 无任何语法错误、缺 key、多余 key、空值与占位符不一致时返回 `true`。
    pub fn is_clean(&self) -> bool {
        self.issue_count() == 0
    }

    /// 报告中累计发现的问题总数。
    pub fn issue_count(&self) -> usize {
        self.syntax_errors.len()
            + self.missing_keys.len()
            + self.extra_keys.len()
            + self.empty_values.len()
            + self.placeholder_mismatches.len()
    }
}

struct LocaleCatalogScan {
    bundle: FluentBundle<FluentResource>,
    messages: BTreeMap<String, MessageMeta>,
    file_count: usize,
}

struct MessageMeta {
    has_value: bool,
    variables: BTreeSet<String>,
}

/// 校验 `<dir>/<locale>/*.ftl` 的完整性：扫描全部 `.ftl` 语法与重复 key，以 `default_locale` 为基准检查 `supported` 的缺 key、多余 key、空值与 `{$var}` 变量集一致性。
pub fn check_catalog_integrity(
    dir: &Path,
    default_locale: &Locale,
    supported: &[Locale],
) -> I18nIntegrityReport {
    let mut report = I18nIntegrityReport {
        dir: dir.to_path_buf(),
        default_locale: default_locale.clone(),
        supported: supported.to_vec(),
        checked_files: 0,
        baseline_keys: 0,
        syntax_errors: Vec::new(),
        missing_keys: Vec::new(),
        extra_keys: Vec::new(),
        empty_values: Vec::new(),
        placeholder_mismatches: Vec::new(),
    };

    let entries = match sorted_entries(dir) {
        Ok(entries) => entries,
        Err(message) => {
            report.syntax_errors.push(SyntaxIssue {
                locale: None,
                file: Some(dir.to_path_buf()),
                message,
            });
            return report;
        }
    };

    let mut scans: BTreeMap<Locale, LocaleCatalogScan> = BTreeMap::new();
    for locale_dir in entries {
        if !locale_dir.is_dir() {
            continue;
        }
        let Some(tag) = locale_dir.file_name().and_then(|name| name.to_str()) else {
            report.syntax_errors.push(SyntaxIssue {
                locale: None,
                file: Some(locale_dir),
                message: "locale directory name is not valid UTF-8".to_owned(),
            });
            continue;
        };
        let locale = match Locale::parse(tag) {
            Ok(locale) => locale,
            Err(error) => {
                report.syntax_errors.push(SyntaxIssue {
                    locale: Some(tag.to_owned()),
                    file: Some(locale_dir),
                    message: error.to_string(),
                });
                continue;
            }
        };
        let scan = scan_locale_dir(&locale, &locale_dir, &mut report);
        report.checked_files += scan.file_count;
        scans.insert(locale, scan);
    }

    // 检查所有受支持语种（含默认语种）是否存在有效目录。
    let mut required_locales: Vec<Locale> = Vec::with_capacity(supported.len() + 1);
    if !supported.contains(default_locale) {
        required_locales.push(default_locale.clone());
    }
    for locale in supported {
        if !required_locales.contains(locale) {
            required_locales.push(locale.clone());
        }
    }
    for locale in &required_locales {
        match scans.get(locale) {
            None => report.syntax_errors.push(SyntaxIssue {
                locale: Some(locale.to_string()),
                file: Some(dir.join(locale.as_str())),
                message: format!("supported locale {locale} has no catalog directory"),
            }),
            Some(scan) if scan.file_count == 0 => report.syntax_errors.push(SyntaxIssue {
                locale: Some(locale.to_string()),
                file: Some(dir.join(locale.as_str())),
                message: format!("supported locale {locale} has no .ftl files"),
            }),
            Some(_) => {}
        }
    }

    // 检查所有已加载受支持语种的空值。
    for locale in &required_locales {
        if let Some(scan) = scans.get(locale) {
            for (key, meta) in &scan.messages {
                if is_empty_message(&scan.bundle, key, meta) {
                    report.empty_values.push(LocaleKeyIssue {
                        locale: locale.clone(),
                        key: key.clone(),
                    });
                }
            }
        }
    }

    // 以默认语种为基准对比其余受支持语种。
    let Some(baseline) = scans.get(default_locale) else {
        return report;
    };
    report.baseline_keys = baseline.messages.len();

    for locale in supported {
        if locale == default_locale {
            continue;
        }
        let Some(target) = scans.get(locale) else {
            continue;
        };
        for (key, base_meta) in &baseline.messages {
            match target.messages.get(key) {
                None => report.missing_keys.push(LocaleKeyIssue {
                    locale: locale.clone(),
                    key: key.clone(),
                }),
                Some(target_meta) if base_meta.variables != target_meta.variables => {
                    report.placeholder_mismatches.push(PlaceholderMismatch {
                        locale: locale.clone(),
                        key: key.clone(),
                        expected: base_meta.variables.clone(),
                        actual: target_meta.variables.clone(),
                    });
                }
                Some(_) => {}
            }
        }
        for key in target.messages.keys() {
            if !baseline.messages.contains_key(key) {
                report.extra_keys.push(LocaleKeyIssue {
                    locale: locale.clone(),
                    key: key.clone(),
                });
            }
        }
    }

    report
}

fn scan_locale_dir(
    locale: &Locale,
    locale_dir: &Path,
    report: &mut I18nIntegrityReport,
) -> LocaleCatalogScan {
    let mut scan = LocaleCatalogScan {
        bundle: new_bundle(locale),
        messages: BTreeMap::new(),
        file_count: 0,
    };

    let files = match sorted_entries(locale_dir) {
        Ok(files) => files,
        Err(message) => {
            report.syntax_errors.push(SyntaxIssue {
                locale: Some(locale.to_string()),
                file: Some(locale_dir.to_path_buf()),
                message,
            });
            return scan;
        }
    };

    for file in files {
        if file.extension().is_none_or(|ext| ext != "ftl") || !file.is_file() {
            continue;
        }
        scan.file_count += 1;
        let source = match fs::read_to_string(&file) {
            Ok(source) => source,
            Err(error) => {
                report.syntax_errors.push(SyntaxIssue {
                    locale: Some(locale.to_string()),
                    file: Some(file),
                    message: error.to_string(),
                });
                continue;
            }
        };

        let resource = match FluentResource::try_new(source.clone()) {
            Ok(resource) => resource,
            Err((partial, errors)) => {
                report.syntax_errors.push(SyntaxIssue {
                    locale: Some(locale.to_string()),
                    file: Some(file.clone()),
                    message: join_errors(errors.iter()),
                });
                partial
            }
        };

        for parsed in extract_messages(&source) {
            match scan.messages.entry(parsed.key) {
                std::collections::btree_map::Entry::Occupied(entry) => {
                    report.syntax_errors.push(SyntaxIssue {
                        locale: Some(locale.to_string()),
                        file: Some(file.clone()),
                        message: format!("duplicate message `{}` in locale {locale}", entry.key()),
                    });
                }
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(MessageMeta {
                        has_value: parsed.has_value,
                        variables: parsed.variables,
                    });
                }
            }
        }

        if let Err(errors) = scan.bundle.add_resource(resource) {
            // 重复消息已在上面记录，此处仅兜底捕获 term 重复等其余 bundle 冲突。
            let non_message_errors: Vec<_> = errors
                .into_iter()
                .filter(|error| !error.to_string().contains("existing message"))
                .collect();
            if !non_message_errors.is_empty() {
                report.syntax_errors.push(SyntaxIssue {
                    locale: Some(locale.to_string()),
                    file: Some(file),
                    message: join_errors(non_message_errors.iter()),
                });
            }
        }
    }

    scan
}

fn is_empty_message(bundle: &FluentBundle<FluentResource>, key: &str, meta: &MessageMeta) -> bool {
    if !meta.has_value {
        return true;
    }
    let Some(pattern) = bundle.get_message(key).and_then(|message| message.value()) else {
        return true;
    };
    if !meta.variables.is_empty() {
        return false;
    }
    let mut errors = Vec::new();
    take_rejection();
    let text = bundle.format_pattern(pattern, None, &mut errors);
    let rejected = take_rejection();
    errors.is_empty() && rejected.is_none() && text.trim().is_empty()
}

fn sorted_entries(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut entries = fs::read_dir(dir)
        .map_err(|error| error.to_string())?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    entries.sort();
    Ok(entries)
}
