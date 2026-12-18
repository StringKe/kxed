# 随机抽取与结果核验

用 `kxed::utils::draw` 洗牌、不放回抽取或公开核验抽签结果。开启 `utils-draw` 后直接调用，无需注册插件。

## 快速接入

`utils-draw` 需要当前源码。下例假设应用与 `kxed` 仓库在同一父目录，路径和本地补丁见[源码接入](../../../docs/how-to/UPGRADING.md#在独立项目试用当前源码)。

```toml
[dependencies]
kxed = { path = "../kxed/crates/kxed", features = ["utils-draw"] }
```

下面的 Procedure 演示从一组字符串中抽取指定数量的结果。正式活动应从服务端读取已经确认的名单，先检查参与资格、人数和名额。抽取按位置去重，同一用户多次出现在名单中仍可能多次入选。

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::utils::draw::{pick_without_replacement, DrawError};
use kxed::prelude::*;

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
#[garde(allow_unvalidated)]
pub struct DrawInput {
    pub candidates: Vec<String>,
    pub count: usize,
}

#[mutation(name = "lottery.draw", post = "/api/lottery/draw")]
pub async fn draw_winners(_ctx: &AppCtx, input: DrawInput) -> Result<Vec<String>, AppErr> {
    pick_without_replacement(&input.candidates, input.count).map_err(|err| match err {
        DrawError::PoolTooSmall { .. } => AppErr::unprocessable("抽取数超过候选数"),
        other => AppErr::internal(other),
    })
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new().run().await
}
```

## 选择随机源与核验结果

### 无偏洗牌与不放回抽取

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed::utils::draw::{pick_without_replacement, shuffle, DrawError};

fn deal() -> Result<(Vec<u8>, Vec<&'static str>), DrawError> {
    let mut deck: Vec<u8> = (0..52).collect();
    shuffle(&mut deck)?;
    let winners = pick_without_replacement(&["ana", "bo", "cy", "dee", "eli"], 2)?;
    Ok((deck, winners))
}
```

- `shuffle` 使用 Fisher-Yates 洗牌和拒绝采样，避免取模偏差。
- `pick_without_replacement(&pool, k)` 只记录前 `k` 次交换的索引。抽取数超过候选数返回 `DrawError::PoolTooSmall`，随机源出错返回 `DrawError::Entropy`。

### 可插拔熵源

需要接入外部硬件随机源、独立熵池、统计检测样本采集或确定性测试桩时，可实现 `EntropySource` trait，并通过对应注入入口替代默认的 `OsEntropy`：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed::utils::draw::{
    draw_bytes_with, pick_without_replacement_with, shuffle_with, DrawError, EntropySource,
    OsEntropy, Seed,
};

struct CustomEntropy;

impl EntropySource for CustomEntropy {
    fn fill_bytes(&mut self, dest: &mut [u8]) -> Result<(), DrawError> {
        OsEntropy.fill_bytes(dest)
    }
}

fn draw_with_custom_source() -> Result<(), DrawError> {
    let mut source = CustomEntropy;
    let mut deck: Vec<u8> = (0..52).collect();
    shuffle_with(&mut deck, &mut source)?;
    let _hand = pick_without_replacement_with(&deck, 5, &mut source)?;
    let _seed = Seed::from_entropy(&mut source)?;
    let _sample = draw_bytes_with(64, &mut source)?;
    Ok(())
}
```

- `OsEntropy` 是基于 `getrandom` 的默认实现，与无后缀的 `shuffle`、`pick_without_replacement`、`Seed::random` 行为完全一致。
- 任意 `EntropySource::fill_bytes` 返回错误时，所有注入入口立即中止并向上返回 `DrawError::Entropy`（fail-closed），不会静默回退到其他随机源。

### Commit-Reveal 公开核验见证

[Commitment::verify](../../utils/src/draw/commitment.rs) 按收到的结果长度重新抽取。承诺只绑定种子，应用还需提前公布候选名单、顺序和抽取数量。否则即使核验通过，也无法证明公布了全部名额。

1. 抽取前固定本轮标识、名单、顺序与名额。用 `Seed::random()?` 生成种子，调用 `Commitment::new(seed)`，公布 64 个十六进制字符组成的承诺值，保管好 `reveal`。
2. 用同一个揭示值调用 `reveal.shuffle` 或 `reveal.pick_without_replacement`，保存有序结果。
3. 结束后公开 `reveal.to_hex()`。核验方先比较结果长度与约定名额，再用原始承诺和原始名单复算。

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed::utils::draw::{Commitment, DrawError, Reveal, Seed};

fn round() -> Result<(), DrawError> {
    let deck: Vec<u8> = (0..52).collect();
    let (commitment, reveal) = Commitment::new(Seed::random()?);
    let published = commitment.to_string();
    let hand = reveal.pick_without_replacement(&deck, 3)?;
    let revealed = reveal.to_hex();

    let checked: Commitment = published.parse()?;
    checked.verify(&Reveal::from_hex(&revealed)?, &deck, &hand)?;
    Ok(())
}
```

| 核验结果 | 如何处理 |
| --- | --- |
| `DrawError::InvalidHex` | 检查公开见证值的十六进制格式和长度 |
| `DrawError::RevealMismatch` | 核对承诺和揭示值是否来自同一轮 |
| `DrawError::ResultMismatch` | 逐项检查候选池顺序、结果顺序与名额 |
| `Ok(())` | 所提供的结果与该种子在该名单上的抽取前缀一致。另行核对活动规则与名单完整性 |

`Seed` 和 `Reveal` 的 `Debug` 输出会脱敏。`to_hex()` 返回可用于复算的完整揭示值，抽取结束前不能写入公开日志。
