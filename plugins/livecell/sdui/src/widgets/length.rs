//! CSS 长度白名单：只放行「非负十进制数加固定单位」。组件把长度写进 inline style 的
//! 自定义属性时先过这里，`1rem;position:fixed` 这类取值因此进不了样式。

const UNITS: [&str; 9] = ["px", "rem", "em", "ch", "lh", "vh", "vw", "%", "fr"];

/// 通过时原样返回去掉首尾空白的取值，否则返回 `None`，调用方退回自己的默认值。
pub fn css_length(value: &str) -> Option<&str> {
    let text = value.trim();
    let unit = UNITS.iter().find(|unit| text.ends_with(*unit))?;
    let number = &text[..text.len() - unit.len()];
    let mut dots = 0;
    let digits = !number.is_empty()
        && number.len() <= 12
        && number.chars().all(|character| {
            if character == '.' {
                dots += 1;
                true
            } else {
                character.is_ascii_digit()
            }
        });
    (digits && dots <= 1 && number != ".").then_some(text)
}
