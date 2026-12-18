//! Rust 源码按行拆成两份文本，行号不变：注释与字符串字面量是给人读的文字，其余是代码本身。
//! 旧名在两边的查法不同，`removed_names` 扫生产源码的前一份，`code_identifiers` 扫后一份与测试源码的前一份。

/// 一次扫描拆出的各份文本，行号都与源文件一致；仅将受 `#[cfg(test)]` 约束的项计入测试。
pub(super) struct RustText {
    /// 生产部分的注释与字符串字面量，代码换成空格，内联测试模块置空。
    pub(super) prose: String,
    /// 只留内联测试模块里的注释与字符串，之前的生产部分置空。
    pub(super) test_prose: String,
    /// 全部注释与字符串，不区分内联测试模块。
    pub(super) all_prose: String,
    /// 只留代码，注释、字符串与字符字面量换成空格；测试代码照常保留。
    pub(super) code: String,
}

pub(super) fn split(source: &str) -> RustText {
    let mut state = crate::rust_lines::RustLines::default();
    let mut parts: [Vec<String>; 4] = Default::default();
    for line in source.lines() {
        let (prose, code, testing) = state.split(line);
        let (production, test) = match testing {
            true => (String::new(), prose.clone()),
            false => (prose.clone(), String::new()),
        };
        for (part, text) in parts.iter_mut().zip([production, test, prose, code]) {
            part.push(text);
        }
    }
    let [prose, test_prose, all_prose, code] = parts.map(|part| part.join("\n"));
    RustText {
        prose,
        test_prose,
        all_prose,
        code,
    }
}

/// [`RustText::prose`]。
#[cfg(test)]
pub(super) fn comments_and_strings(source: &str) -> String {
    split(source).prose
}

/// [`RustText::test_prose`]。
#[cfg(test)]
pub(super) fn inline_test_comments_and_strings(source: &str) -> String {
    split(source).test_prose
}

/// [`RustText::all_prose`]。
#[cfg(test)]
pub(super) fn all_comments_and_strings(source: &str) -> String {
    split(source).all_prose
}

/// [`RustText::code`]。
pub(super) fn code_only(source: &str) -> String {
    split(source).code
}
