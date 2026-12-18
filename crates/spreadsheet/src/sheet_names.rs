use std::collections::{HashMap, HashSet};

const MAX_UNITS: usize = 31;

#[derive(Default)]
pub(crate) struct SheetNames {
    used: HashSet<String>,
    next: HashMap<(String, u32), usize>,
}

impl SheetNames {
    pub(crate) fn reserve(&mut self, name: &str) -> String {
        let cleaned: String = name
            .chars()
            .filter(|ch| matches!(ch, '\t' | '\n' | '\r' | ' '..='\u{fffd}' | '\u{10000}'..))
            .filter(|ch| !matches!(ch, '\\' | '/' | '?' | '*' | '[' | ']' | ':'))
            .collect();
        let base = prefix(cleaned.trim().trim_matches('\''), MAX_UNITS).trim_end_matches('\'');
        let base = if base.trim().is_empty() {
            "Sheet"
        } else {
            base
        };
        if self.used.insert(base.to_lowercase()) {
            return base.to_owned();
        }

        let mut first = 2usize;
        loop {
            let digits = first.ilog10() + 1;
            let stem = prefix(base, MAX_UNITS - 1 - digits as usize);
            let key = (stem.to_lowercase(), digits);
            let next = self.next.entry(key).or_insert(first);
            let end = 10usize.pow(digits);
            while *next < end {
                let candidate = format!("{stem}_{next}");
                *next += 1;
                if self.used.insert(candidate.to_lowercase()) {
                    return candidate;
                }
            }
            first = end;
        }
    }
}

fn prefix(text: &str, mut units: usize) -> &str {
    for (index, ch) in text.char_indices() {
        if ch.len_utf16() > units {
            return &text[..index];
        }
        units -= ch.len_utf16();
    }
    text
}
