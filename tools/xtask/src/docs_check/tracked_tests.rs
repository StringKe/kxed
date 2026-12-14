use super::Tracked;

#[test]
fn native_claude_documents_and_the_third_party_readme_are_checked_but_upstream_copies_are_not() {
    let tracked = Tracked::new(
        [
            "third_party/README.md",
            "third_party/fred/README.md",
            "third_party/fred/docs/CHANGELOG.md",
            "CLAUDE.md",
            ".claude/rules/code-shape.md",
            ".claude/references/architecture.md",
            ".claude/skills/add-plugin/SKILL.md",
            ".claude/commands/gates.md",
            ".claude/agents/gate-runner.md",
            ".claude/worktrees/check/CLAUDE.md",
            "docs/reference/SPEC.md",
        ]
        .map(str::to_owned),
    );
    let checked: Vec<&str> = tracked.markdown().collect();
    assert_eq!(
        checked,
        [
            ".claude/agents/gate-runner.md",
            ".claude/commands/gates.md",
            ".claude/references/architecture.md",
            ".claude/rules/code-shape.md",
            ".claude/skills/add-plugin/SKILL.md",
            "CLAUDE.md",
            "docs/reference/SPEC.md",
            "third_party/README.md",
        ]
    );
}
