# Repository code rules

`cargo xtask code-shape` 扫描 Git 已跟踪和未忽略的新代码文件，强制每个文件最多 350 行、每个连续 comment block 最多 3 行。范围包括 Rust、shell、常见脚本和编译语言源码，以及 Cargo、JSON、YAML、service、env、proxy、Dockerfile、Caddyfile 和 Makefile 等可执行配置；Markdown、lockfile 和生成目录不按代码文件计数。

```bash
cargo test --locked -p xtask
cargo xtask code-shape
```

真实零环境进程的默认端口、完整协议和 SIGTERM 退出由独立运行时门禁验证：

```bash
cargo xtask default-process-smoke
```

发布包门禁把清单中的 publishable product crates 打成 `.crate`、检查 package metadata 与 README，再解包到仓库外临时目录。它会编译并运行只声明 `kxed` 的 [`facade consumer`](fixtures/package-consumer)，也会编译并运行直接组合 `kxed-core`、官方 cache plugin 与第三方 Plugin 的 [`plugin consumer`](fixtures/plugin-consumer)。这些门禁验证真实 lifecycle 和 API 行为，不解析或断言 Rust 源代码文本。

```bash
cargo xtask package
```

需要较长说明时写入附近的 Markdown 设计文档，代码注释只保留局部 WHY。拆文件必须按职责命名，不使用无语义的数字分片。
