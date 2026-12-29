// vite.config.ts 里 no-restricted-imports 用的路径正则。oxlint 不支持前瞻，写了也不报错，只是永远不匹配。
// 任何位置的 `..` 段都算出了目录，`./../x` 与 `../x` 同样拦下。
export const PARENT_SEGMENT = '(^|/)\\.\\.(/|$)'
// `./../../x` 能绕过按 `../../` 开头匹配的规则。
export const DOT_PARENT_ESCAPE = '^(\\./)+\\.\\./\\.\\.(/|$)'
// tests/ 引用分层源码写 # 别名；entries 没有别名，仍写相对路径。
export const RELATIVE_LAYER_SOURCE = '^(\\.{1,2}/)+src/(foundation|runtime|components|patterns|shell|sdk)/'
