# kxed

kxed 是 Rust backend framework：在一份代码里写 HTTP、WebSocket、业务 TCP、业务 UDP、Task、Cron 和 Event，构建一个 binary，用同一套 API 运行一个或多个进程。`N=1` 是普通 backend 进程，`N>1` 只增加执行面，不改变 handler、业务类型或应用结构。`NodeId`、membership、mesh、steal、`tell`、`ask` 和选主属于框架内部 Fabric，不进入 `kxed::prelude`。

kxed 不是 CLI、代码生成器、持久消息系统或服务网格。

## 结构

- `crates/`：framework 能力与 facade `kxed`。
- `plugins/`：独立发布的官方集成，含 UI engine `kxed-livewire`。
- `examples/`：普通 consumer。
- `benchmark/`：唯一性能、容量与多进程资产，直接链接当前产品代码。
- `deploy/`：compose、ec2、k8s、observability，全部运行同一 full-backend image。
- `tests/`：runtime 进程验证、deploy 镜像与静态验证、repo 打包门禁。
- `tools/xtask/`：全 Rust 自动化，`cargo xtask` 是 `.cargo/config.toml` 的 alias。
- `docs/`：产品合同，索引见 `architecture` reference。

## 关键约束

- Rust 固定 `1.98.0`（`rust-toolchain.toml`）。所有 cargo 命令带 `--locked`，根 `Cargo.lock` 是唯一依赖锁。
- 完成声明必须有当前运行证据。无法执行的检查标记 `UNKNOWN`，静态阅读不能写成 `PASS`。
- `README.md`、`CONTRIBUTING.md`、`SECURITY.md` 和 `docs/` 是产品交付物，行为变化时同步更新。
- 仓库自动化只用 Rust `xtask`，不引入 Python 或 Ruby 脚手架。

## Done means

```bash
cargo test --locked -p xtask
cargo xtask code-shape
```

完整门禁与触发条件见 `verification-gates` rule。AI 配置源在 `.stdai/standards/`，不要编辑带 stdagent marker 的文件；改源后运行 `stdagent sync --strict`、`stdagent status`、`stdagent budget --rendered`。
