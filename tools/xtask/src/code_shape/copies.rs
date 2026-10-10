//! xtask 不依赖 facade，否则每次 `cargo xtask` 都要先编译整个 facade；两边共用的实现各放一份，这里保证逐字节相同。

use std::path::Path;

/// 每组路径相对仓库根。
pub const IDENTICAL: &[[&str; 2]] = &[[
    "crates/kxed/src/testing/freeze/stop.rs",
    "tools/xtask/src/support/freeze/stop.rs",
]];

pub fn failures(root: &Path) -> Vec<String> {
    IDENTICAL
        .iter()
        .filter_map(|pair| diverged(pair, &pair.map(|name| std::fs::read(root.join(name)).ok())))
        .collect()
}

/// 内容不同时指出第一处不同的行号，缺任一份时同样失败。
pub fn diverged(pair: &[&str; 2], contents: &[Option<Vec<u8>>; 2]) -> Option<String> {
    let [first, second] = pair;
    match contents {
        [Some(left), Some(right)] if left == right => None,
        [Some(left), Some(right)] => {
            let same = left
                .split(|byte| *byte == b'\n')
                .zip(right.split(|byte| *byte == b'\n'))
                .take_while(|(a, b)| a == b)
                .count();
            Some(format!(
                "{second}:{}: differs from {first}; edit both copies so they stay byte-identical",
                same + 1
            ))
        }
        _ => Some(format!(
            "{first} and {second} must both exist as byte-identical copies"
        )),
    }
}
