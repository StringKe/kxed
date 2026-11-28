use kxed_core::section_checks;

/// 未认领 namespace 与已登记 section 仅相差 1..=2 次单字符编辑时，给出拼写修正提示。
pub(super) fn unclaimed_hints(unclaimed: &[String]) -> Vec<String> {
    if unclaimed.is_empty() {
        return Vec::new();
    }
    let known: Vec<&str> = section_checks()
        .into_iter()
        .map(|check| check.namespace)
        .collect();
    let mut hints = Vec::new();
    for name in unclaimed {
        if let Some(best) = closest(name, &known) {
            let env_prefix = best.replace('.', "__").to_ascii_uppercase();
            hints.push(format!(
                "unclaimed namespace `{name}` is close to `{best}`; rename `config/{name}.toml` to `config/{best}.toml` or use `{best}.*` / `KXED__{env_prefix}__*`"
            ));
        }
    }
    hints
}

fn closest<'a>(target: &str, candidates: &[&'a str]) -> Option<&'a str> {
    candidates
        .iter()
        .copied()
        .filter(|candidate| *candidate != target)
        .filter_map(|candidate| {
            let dist = edit_distance(target, candidate);
            let limit = if target.len().min(candidate.len()) <= 3 {
                1
            } else {
                2
            };
            (dist <= limit).then_some((dist, candidate))
        })
        .min_by_key(|(dist, candidate)| (*dist, *candidate))
        .map(|(_, candidate)| candidate)
}

fn edit_distance(left: &str, right: &str) -> usize {
    let right_bytes = right.as_bytes();
    let mut prev: Vec<usize> = (0..=right_bytes.len()).collect();
    let mut curr = vec![0; right_bytes.len() + 1];
    for (i, &lb) in left.as_bytes().iter().enumerate() {
        curr[0] = i + 1;
        for (j, &rb) in right_bytes.iter().enumerate() {
            let cost = usize::from(lb != rb);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[right_bytes.len()]
}
