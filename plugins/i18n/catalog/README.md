# kxed-i18n

`kxed-i18n` 是不依赖 kxed runtime 的文案目录与语言协商：

- `Catalog` 用 [Fluent](https://projectfluent.org/)（FTL）书写文案，语法错误与重复定义在构建时失败。
- `load_dir` 读取 `<dir>/<locale>/*.ftl` 目录树，子目录名是 BCP 47 语言标签。
- `negotiate` 按显式 cookie、账户偏好、`Accept-Language` 的顺序协商，每个来源不在可协商集合里就落到下一个，最后是默认语言。
- `I18n` 组合目录、默认语言与可协商集合，`t` 与 `t_with` 查不到 key 时先回落到默认语言，再原样返回 key，并按 locale 累计缺 key 次数。

HTTP 应用不直接用本 crate，而是经 facade feature `i18n` 使用 [`kxed-plugin-i18n`](../README.md)，它负责配置加载与 `RequestLocale` extractor。
