use super::{identifier, is_comment};

pub(super) fn signatures(lines: &[&str]) -> Vec<(usize, String)> {
    let mut expanded = Vec::new();
    let mut closure = None;
    for (index, line) in lines.iter().enumerate() {
        let text = line.trim();
        if is_comment(text) || text.starts_with('#') {
            continue;
        }
        if let Some((name, rest)) = text.split_once('!') {
            if rest.trim() == "{" {
                closure = match name.trim() {
                    "value_builders" => Some(false),
                    "closure_builders" => Some(true),
                    _ => None,
                };
                continue;
            }
        }
        if text == "}" {
            closure = None;
        }
        if let Some(is_closure) = closure {
            if let Some(signature) = signature(text, is_closure) {
                expanded.push((index, signature));
            }
        }
    }
    expanded
}

fn signature(text: &str, closure: bool) -> Option<String> {
    let (name, rest) = text.strip_suffix(';')?.split_once('(')?;
    let name = name.trim();
    if name.is_empty() || identifier(name) != name {
        return None;
    }
    let args = rest.split("=>").next()?.trim().strip_suffix(')')?.trim();
    let parameter = if closure {
        let (arg, ty) = args.split_once(':')?;
        format!(", {}: impl IntoClosure<{}>", arg.trim(), ty.trim())
    } else if args.is_empty() {
        String::new()
    } else {
        format!(", {args}")
    };
    Some(format!(
        "    pub fn {name}(mut self{parameter}) -> Self {{}}"
    ))
}
