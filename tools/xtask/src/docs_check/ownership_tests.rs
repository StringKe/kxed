use super::ownership::{entries, run};
use super::Tracked;

const README: &str = "# 文档\n\n## 细节归属\n\n| 细节 | 识别文本 | 主参考 |\n|---|---|---|\n| Task 上限 | `63,001`、`64,504` | `SPEC.md#71-封闭类型和声明` |\n| 单帧上限 | `65024` | `RESIDENT.md` |\n";
const SPEC: &str =
    "# 规格\n\n## 7.1 封闭类型和声明\n\n输入上限 63,001 字节，结果上限 64,504 字节。\n";
const RESIDENT: &str = "# Resident\n\n单帧上限 65024。\n";

fn repository(files: &[(&str, &str)]) -> Vec<String> {
    let directory = tempfile::tempdir().unwrap();
    for (path, content) in files {
        let path = directory.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }
    let tracked = Tracked::new(files.iter().map(|(path, _)| (*path).to_owned()));
    run(directory.path(), &tracked).unwrap()
}

fn owned(extra: &[(&str, &str)]) -> Vec<String> {
    let mut files = vec![
        ("docs/maintainers/WRITING.md", README),
        ("docs/maintainers/SPEC.md", SPEC),
        ("docs/maintainers/RESIDENT.md", RESIDENT),
    ];
    files.extend_from_slice(extra);
    repository(&files)
}

#[test]
fn the_registry_resolves_owners_relative_to_manual() {
    let (found, failures) = entries(README);
    assert!(failures.is_empty(), "{failures:?}");
    let owners: Vec<(&str, Option<&str>, Vec<&str>)> = found
        .iter()
        .map(|entry| {
            (
                entry.owner.as_str(),
                entry.anchor.as_deref(),
                entry.texts.iter().map(String::as_str).collect(),
            )
        })
        .collect();
    assert_eq!(
        owners,
        [
            (
                "docs/maintainers/SPEC.md",
                Some("71-封闭类型和声明"),
                vec!["63,001", "64,504"]
            ),
            ("docs/maintainers/RESIDENT.md", None, vec!["65024"])
        ]
    );
    assert!(owned(&[]).is_empty());
}

#[test]
fn a_registered_text_outside_its_owner_fails_except_inside_code_blocks() {
    let page = "# 任务\n\n上限是 63,001。\n\n```text\n63,001\n```\n\n| 键 | 值 |\n|---|---|\n| 帧 | 65024 |\n";
    assert_eq!(
        owned(&[("docs/guide/01-start.md", page), ("CHANGELOG.md", "63,001\n")]),
        [
            "docs/guide/01-start.md:3: `63,001` is owned by docs/maintainers/SPEC.md#71-封闭类型和声明; replace the detail with a link to docs/maintainers/SPEC.md#71-封闭类型和声明",
            "docs/guide/01-start.md:11: `65024` is owned by docs/maintainers/RESIDENT.md; replace the detail with a link to docs/maintainers/RESIDENT.md",
        ]
    );
}

#[test]
fn a_registered_phrase_inside_a_prose_sentence_fails_but_a_link_sentence_passes() {
    let readme = "| 细节 | 识别文本 | 主参考 |\n|---|---|---|\n| WebSocket 复查 | `按认证记录复查`、`只用 WebSocket 的客户端` | `AUTH.md#撤销与活动` |\n";
    let auth = "# 认证\n\n## 撤销与活动\n\n连接上每次调用按认证记录复查，只用 WebSocket 的客户端不会被闲置登出。\n";
    let copied = "# WebSocket\n\n| 方法 | 用途 |\n|---|---|\n| `require_identity().await?` | 每次调用都按认证记录复查并记录活动 |\n\n只用 WebSocket 的客户端靠检查续期。\n";
    let linked = "# WebSocket\n\n连接上每次调用复查身份，见 [认证合同](../AUTH.md#撤销与活动)。\n";
    let found = repository(&[
        ("docs/maintainers/WRITING.md", readme),
        ("docs/maintainers/AUTH.md", auth),
        ("docs/guide/03-websocket.md", copied),
        ("docs/guide/02-http.md", linked),
    ]);
    assert_eq!(
        found,
        [
            "docs/guide/03-websocket.md:5: `按认证记录复查` is owned by docs/maintainers/AUTH.md#撤销与活动; replace the detail with a link to docs/maintainers/AUTH.md#撤销与活动",
            "docs/guide/03-websocket.md:7: `只用 WebSocket 的客户端` is owned by docs/maintainers/AUTH.md#撤销与活动; replace the detail with a link to docs/maintainers/AUTH.md#撤销与活动",
        ]
    );
}

#[test]
fn a_copied_exit_code_or_command_process_outcome_fails_and_a_link_passes() {
    let readme = "| 细节 | 识别文本 | 主参考 |\n|---|---|---|\n| 退出码 | `存储或远程节点不可用`、`已回滚或停机` | `SPEC.md#2-应用依赖和入口` |\n| 命令进程 | `命令进程没有任何连接` | `SPEC.md#21-命令进程` |\n";
    let spec = "# 规格\n\n## 2. 应用依赖和入口\n\n| 退出码 | 含义 |\n|---|---|\n| 69 | 存储或远程节点不可用 |\n| 130 | 收到信号，已回滚或停机 |\n\n### 2.1 命令进程\n\n| 调用 | 结局 |\n|---|---|\n| `ctx.push(uid, event)` | 拒绝：命令进程没有任何连接 |\n";
    let copied = "# 运维命令\n\n0 成功，69 存储或远程节点不可用。\n\n| 调用 | 结局 |\n|---|---|\n| `ctx.push` | 命令进程没有任何连接 |\n";
    let linked = "# 插件\n\n退出码各取值见 [SPEC 第 2 节的退出码表](SPEC.md#2-应用依赖和入口)。\n";
    let found = repository(&[
        ("docs/maintainers/WRITING.md", readme),
        ("docs/maintainers/SPEC.md", spec),
        ("docs/guide/04-commands.md", copied),
        ("docs/PLUGIN.md", linked),
    ]);
    assert_eq!(
        found,
        [
            "docs/guide/04-commands.md:3: `存储或远程节点不可用` is owned by docs/maintainers/SPEC.md#2-应用依赖和入口; replace the detail with a link to docs/maintainers/SPEC.md#2-应用依赖和入口",
            "docs/guide/04-commands.md:7: `命令进程没有任何连接` is owned by docs/maintainers/SPEC.md#21-命令进程; replace the detail with a link to docs/maintainers/SPEC.md#21-命令进程",
        ]
    );
}

#[test]
fn a_stale_registration_fails() {
    let renamed = SPEC
        .replace("7.1 封闭类型和声明", "7.1 声明")
        .replace("64,504", "64,000");
    let found = repository(&[
        ("docs/maintainers/WRITING.md", README),
        ("docs/maintainers/SPEC.md", renamed.as_str()),
        ("docs/maintainers/RESIDENT.md", RESIDENT),
    ]);
    assert_eq!(
        found,
        [
            "docs/maintainers/WRITING.md:7: docs/maintainers/SPEC.md has no heading `71-封闭类型和声明`",
            "docs/maintainers/WRITING.md:7: `64,504` no longer appears in its owner docs/maintainers/SPEC.md; update or remove the registration",
        ]
    );
    let missing = repository(&[
        ("docs/maintainers/WRITING.md", README),
        ("docs/maintainers/SPEC.md", SPEC),
    ]);
    assert_eq!(
        missing,
        ["docs/maintainers/WRITING.md:8: owner `RESIDENT.md` does not exist"]
    );
}

#[test]
fn a_missing_or_malformed_registry_fails() {
    let (_, failures) = entries("# 文档\n\n## 细节归属\n\n没有表。\n");
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(
        failures[0]
            .starts_with("docs/maintainers/WRITING.md has no `| 细节 | 识别文本 | 主参考 |` table"),
        "{failures:?}"
    );
    let malformed = "| 细节 | 识别文本 | 主参考 |\n|---|---|---|\n| 无代码 | 63,001 | `SPEC.md` |\n| 无主参考 | `65024` | RESIDENT.md |\n";
    let (found, failures) = entries(malformed);
    assert!(found.is_empty());
    assert_eq!(
        failures,
        [
            "docs/maintainers/WRITING.md:3: write each 识别文本 as inline code separated by 、",
            "docs/maintainers/WRITING.md:4: write the 主参考 cell as inline code such as `SPEC.md#锚点`",
        ]
    );
}
