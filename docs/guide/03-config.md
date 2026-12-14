# 配置

把每页条数写进 TOML，再用环境变量覆盖。用 `config show` 看生效值，`config check` 检查范围。

## 定义配置结构体

新建 `Cargo.toml`。

```toml
[package]
name = "guide-config"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = "0.0.19-alpha"
```

`PageConfig` 对应配置段 `page` 和环境变量前缀 `KXED__PAGE__`。

新建 `src/page.rs`。

```rust
use kxed::prelude::*;

#[derive(Deserialize, ConfigSection)]
#[config(check = check_page)]
pub(crate) struct PageConfig {
    #[config(default = "kxed")]
    pub(crate) title: String,
    #[config(default = 20)]
    pub(crate) size: usize,
}

fn check_page(config: &PageConfig) -> Result<(), String> {
    if (1..=100).contains(&config.size) {
        Ok(())
    } else {
        Err("size must be in 1..=100".to_owned())
    }
}
```

新建 `src/main.rs`，加载模块。启动时先调用 `check_page`，通过后才监听端口。

```rust
mod page;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new().run().await
}
```

## 验证

用文件把每页条数设为 `50`，显示完整配置。

```bash exec
mkdir -p config
printf 'size = 50\n' > config/page.toml
cargo run -- config show page --all
```

`title` 沿用默认值，`size` 采用文件中的值。

```text output
KEY         VALUE
page.size   50
page.title  kxed
```

同一字段改用环境变量。

```bash exec
KXED__PAGE__SIZE=30 cargo run -- config show page
```

现在 `size` 为 `30`。

```text output
KEY        VALUE
page.size  30
```

将 `KXED__PAGE__SIZE` 设为 `500` 再执行 `cargo run -- config check`。该值超过上限，预检应失败并指出键名。

## 配置来源与覆盖顺序

多层键用双下划线分隔。`KXED_ENV` 选择环境，`KXED_CONFIG_DIR` 指定配置目录。`.env` 只读取框架支持的变量。详见[来源与优先级](../reference/CONFIGURATION.md#来源与优先级)和[加密配置文件](../reference/CONFIGURATION.md#加密配置文件)。

## 改端口

默认地址是 `127.0.0.1:8080`。以下两种方式任选其一。

写 `config/server.toml`：

```toml
[http]
bind = "127.0.0.1:9000"
```

或在启动时指定环境变量。

```bash
KXED__SERVER__HTTP__BIND=127.0.0.1:9000 cargo run
```

## 就绪检查

用 `App::health_check` 检查外部依赖。数据库和 Redis 插件自带连接探测。

<!-- 不编译：本篇工程没有打开 http-client feature；App::health_check 的写法由 crates/kxed/tests/integration/health_check.rs 编译并运行 -->
```rust,ignore
App::new()
    .plugin(HttpClientPlugin::new())
    .health_check("payments", |ctx| async move {
        ctx.http()?.get("https://payments.internal/health").send().await?.error_for_status()?;
        Ok(())
    })
```

连续失败达到 `health_checks.failure_threshold` 后，`/readyz` 返回 `503`，探测成功后恢复 `200`。用 `./app doctor` 查看失败项。
启动配置改动后需重启。需要在线更新业务选项时，见[动态设置](../../crates/plugins/docs/SETTINGS.md)。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 启动提示 `have no ConfigSection` 或 `read by plugins this App does not register` | 环境变量或 TOML 键名拼错，或写了某插件的配置但未注册该插件 | 修正键名拼写，补挂对应 `.plugin(..)`，或调 `App::uses_config::<C>()` 声明由业务自读 |
| 环境变量改了配置但未生效 | 把双下划线 `__` 写成了单下划线，或把 `RUST_LOG` 写进了 `.env` 文件 | 框架配置统一写 `KXED__段名__键名`；`RUST_LOG` 直接在终端或 systemd 环境变量中设置 |
| 编译提示 `takes a number literal` | `#[config(default = ..)]` 给数值或布尔字段加了字符串引号 | 去掉引号写成 `#[config(default = 50)]`，字符串字段才保留引号 |
| 执行 `config check` 卡住超时 | 在 `provide_with` 闭包内发起了阻塞网络请求 | `provide_with` 只构造客户端句柄，需要联网初始化的逻辑改放 `App::plugins_with` |
