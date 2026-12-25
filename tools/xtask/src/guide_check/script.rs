//! 从教程提取验证步骤。标记写在代码块的 info string 上：`bash run` 启动进程，`bash exec` 执行命令，
//! `text input` 是上一条 `websocat` 命令逐行发送的帧，`text output` 是上一条命令的预期输出。
//! 标记集合是封闭的：未知标记、没有标记的预期输出块和不成对的输入输出块都报错并给出行号。

use anyhow::{Context, Result, bail};

const FENCE: &str = "```";
const DIRECTIVE: &str = "<!-- guide-check:";

#[derive(Debug, PartialEq)]
pub(super) enum Step {
    /// `cargo run` 前的 `KEY=VALUE` 环境变量，值已去掉双引号。
    Run {
        line: usize,
        env: Vec<(String, String)>,
    },
    Exec {
        line: usize,
        script: String,
        input: Vec<String>,
        expected: Option<String>,
    },
    /// 停掉 HTTP 监听在该地址上的进程，教程正文写的是「停掉进程 B」。
    Stop { line: usize, address: String },
}

#[derive(Debug)]
pub(super) struct Script {
    pub heading: String,
    pub steps: Vec<Step>,
}

struct Open {
    line: usize,
    language: String,
    tag: Option<String>,
    body: String,
}

pub(super) fn parse(markdown: &str) -> Result<Vec<Script>> {
    let mut scripts: Vec<Script> = Vec::new();
    let mut block: Option<Open> = None;
    let mut marker = String::new();
    for (index, line) in markdown.lines().enumerate() {
        let number = index + 1;
        let trimmed = line.trim();
        if let Some(open) = block.as_mut() {
            if trimmed == FENCE {
                let open = block.take().context("open block")?;
                close(&mut scripts, open, &marker)?;
            } else {
                open.body.push_str(line);
                open.body.push('\n');
            }
            continue;
        }
        if let Some(info) = trimmed.strip_prefix(FENCE) {
            let mut words = info.split_whitespace();
            block = Some(Open {
                line: number,
                language: words.next().unwrap_or_default().to_owned(),
                tag: words.next().map(str::to_owned),
                body: String::new(),
            });
            continue;
        }
        if let Some(title) = trimmed.strip_prefix("## ") {
            scripts.push(Script {
                heading: title.to_owned(),
                steps: Vec::new(),
            });
        } else if let Some(directive) = trimmed.strip_prefix(DIRECTIVE) {
            let step = stop(directive, number)?;
            current(&mut scripts, number)?.push(step);
        }
        if !trimmed.is_empty() {
            marker = trimmed.to_owned();
        }
    }
    if let Some(open) = block {
        bail!("line {}: code block is never closed", open.line);
    }
    for script in &scripts {
        for step in &script.steps {
            if let Step::Exec {
                line,
                script,
                expected: None,
                ..
            } = step
            {
                if script.trim_start().starts_with("websocat ") {
                    bail!("line {line}: a websocat command needs a ```text output block");
                }
            }
        }
    }
    Ok(scripts)
}

fn current(scripts: &mut [Script], line: usize) -> Result<&mut Vec<Step>> {
    match scripts.last_mut() {
        Some(script) => Ok(&mut script.steps),
        None => bail!("line {line}: verification step before the first `## ` heading"),
    }
}

fn close(scripts: &mut [Script], open: Open, marker: &str) -> Result<()> {
    let line = open.line;
    let tracked = matches!(open.language.as_str(), "bash" | "text");
    match (open.language.as_str(), open.tag.as_deref()) {
        ("bash", Some("run")) => {
            let env = run_env(&open.body, line)?;
            current(scripts, line)?.push(Step::Run { line, env });
        }
        ("bash", Some("exec")) => current(scripts, line)?.push(Step::Exec {
            line,
            script: open.body,
            input: Vec::new(),
            expected: None,
        }),
        ("text", Some("input")) => match current(scripts, line)?.last_mut() {
            Some(Step::Exec {
                input,
                expected: None,
                ..
            }) if input.is_empty() => {
                *input = open.body.lines().map(str::to_owned).collect();
            }
            _ => bail!("line {line}: ```text input must directly follow a ```bash exec block"),
        },
        ("text", Some("output")) => match current(scripts, line)?.last_mut() {
            Some(Step::Exec { expected, .. }) if expected.is_none() => {
                *expected = Some(open.body);
            }
            _ => bail!(
                "line {line}: ```text output must follow a ```bash exec block that has no output yet"
            ),
        },
        (_, Some(tag)) if tracked => bail!("line {line}: unknown guide-check tag `{tag}`"),
        ("text", None) if marker.starts_with("预期") => {
            bail!("line {line}: expected output after `{marker}` must be tagged ```text output")
        }
        _ => {}
    }
    Ok(())
}

fn stop(directive: &str, line: usize) -> Result<Step> {
    let Some(address) = directive
        .trim()
        .strip_suffix("-->")
        .and_then(|rest| rest.trim().strip_prefix("stop "))
    else {
        bail!("line {line}: unknown guide-check directive `{directive}`");
    };
    Ok(Step::Stop {
        line,
        address: address.trim().to_owned(),
    })
}

/// 只接受「若干 `KEY=VALUE` 后接 `cargo run`」一种形状，续行符 `\` 连接多行。
fn run_env(body: &str, line: usize) -> Result<Vec<(String, String)>> {
    let joined: Vec<&str> = body
        .lines()
        .map(|text| text.trim().trim_end_matches('\\').trim())
        .collect();
    let mut words = split_words(&joined.join(" "), line)?;
    if words.len() < 2 || words.split_off(words.len() - 2) != ["cargo", "run"] {
        bail!("line {line}: a ```bash run block must end with `cargo run`");
    }
    words
        .into_iter()
        .map(|word| match word.split_once('=') {
            Some((key, value))
                if !key.is_empty()
                    && key.chars().all(|character| {
                        character.is_ascii_uppercase()
                            || character.is_ascii_digit()
                            || character == '_'
                    }) =>
            {
                Ok((key.to_owned(), value.to_owned()))
            }
            _ => bail!("line {line}: `{word}` before `cargo run` is not a KEY=VALUE assignment"),
        })
        .collect()
}

fn split_words(text: &str, line: usize) -> Result<Vec<String>> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    let mut started = false;
    for character in text.chars() {
        match character {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            space if space.is_whitespace() && !quoted => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            other => {
                word.push(other);
                started = true;
            }
        }
    }
    if quoted {
        bail!("line {line}: unbalanced double quote in a ```bash run block");
    }
    if started {
        words.push(word);
    }
    Ok(words)
}
