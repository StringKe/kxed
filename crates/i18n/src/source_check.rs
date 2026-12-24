use crate::ftl::extract_messages;
use crate::{Catalog, I18nError, Locale};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// 待发布文案里的一条问题。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageSourceIssue {
    pub locale: Locale,
    pub key: String,
    pub problem: MessageSourceProblem,
}

#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MessageSourceProblem {
    /// 只有属性、没有正文，客户端会显示成别的语言。
    EmptyValue,
    /// 基准里没有这个键，客户端不会用到，多半是键名写错。
    UnknownKey,
    /// 用了客户端不会传入的变量，界面上会露出 `{$name}`。
    UnknownVariables(BTreeSet<String>),
}

impl fmt::Display for MessageSourceIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { locale, key, .. } = self;
        match &self.problem {
            MessageSourceProblem::EmptyValue => write!(f, "{locale} `{key}` has no value"),
            MessageSourceProblem::UnknownKey => {
                write!(f, "{locale} `{key}` is not in the baseline")
            }
            MessageSourceProblem::UnknownVariables(names) => {
                let names: Vec<_> = names.iter().map(|name| format!("${name}")).collect();
                write!(
                    f,
                    "{locale} `{key}` uses variables the client does not pass: {}",
                    names.join(", ")
                )
            }
        }
    }
}

/// 发布前检查 `(语言, FTL)`：语法错误与同语言重复定义直接返回 `Err`，其余问题逐条列出。
/// `baseline` 是客户端自带的默认语言 FTL，用来核对键名与变量名；译文可以少用变量，不能多用。
pub fn check_message_sources(
    baseline: Option<&str>,
    sources: &[(Locale, &str)],
) -> Result<Vec<MessageSourceIssue>, I18nError> {
    let known = baseline
        .map(|ftl| {
            Catalog::builder().add_ftl("en", ftl)?;
            Ok::<BTreeMap<_, _>, I18nError>(
                extract_messages(ftl)
                    .into_iter()
                    .map(|message| (message.key, message.variables))
                    .collect(),
            )
        })
        .transpose()?;

    let mut builder = Catalog::builder();
    let mut issues = Vec::new();
    for (locale, ftl) in sources {
        builder = builder.add_ftl(locale.as_str(), *ftl)?;
        for message in extract_messages(ftl) {
            let problem = if !message.has_value {
                Some(MessageSourceProblem::EmptyValue)
            } else {
                match known.as_ref().map(|known| known.get(&message.key)) {
                    None => None,
                    Some(None) => Some(MessageSourceProblem::UnknownKey),
                    Some(Some(allowed)) => {
                        let extra: BTreeSet<_> =
                            message.variables.difference(allowed).cloned().collect();
                        (!extra.is_empty()).then_some(MessageSourceProblem::UnknownVariables(extra))
                    }
                }
            };
            if let Some(problem) = problem {
                issues.push(MessageSourceIssue {
                    locale: locale.clone(),
                    key: message.key,
                    problem,
                });
            }
        }
    }
    Ok(issues)
}
