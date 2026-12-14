# 随机抽取与结果核验

用 `kxed::utils::draw` 洗牌、不放回抽取或公开核验抽签结果。开启 `utils-draw` 后直接调用，无需注册插件。

## 快速接入

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = ["utils-draw"] }
```

在业务 Procedure 中直接从候选池公平抽取中奖名单：

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::utils::draw::pick_without_replacement;
use kxed::prelude::*;

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
#[garde(allow_unvalidated)]
pub struct DrawInput {
    pub candidates: Vec<String>,
    pub count: usize,
}

#[mutation(name = "lottery.draw", post = "/api/lottery/draw")]
pub async fn draw_winners(_ctx: &AppCtx, input: DrawInput) -> Result<Vec<String>, AppErr> {
    let winners = pick_without_replacement(&input.candidates, input.count)
        .map_err(|err| AppErr::unprocessable(err.to_string()))?;
    Ok(winners)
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

为便于参与者复算结果，抽签前固定候选池和顺序。

1. **开局前公布承诺**：生成秘密随机种子 `Seed::random()?`，调用 `Commitment::new(seed)` 得到公开承诺哈希 `commitment`（64 位十六进制字符串）下发给客户端，同时在服务端安全保存 `reveal`。
2. **用揭示流执行抽取**：调用确定性的 `reveal.shuffle` 或 `reveal.pick_without_replacement` 产出结果。
3. **结束后公开核验**：公开 `reveal.to_hex()`，任何第三方调用 `commitment.verify(&reveal, &pool, &result)` 即可复算核对：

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

安全与兼容保障：

- `Seed` 与 `Reveal` 的 `Debug` 实现已脱敏，防止开局前意外打入日志泄露。
- 承诺与随机流均采用带版本域分离的 `blake3` 派生函数，跨平台、跨后续框架升级保持逐位确定性可复算；篡改种子返回 `DrawError::RevealMismatch`，篡改候选池顺序或结果返回 `DrawError::ResultMismatch`。承诺与揭示字符串落在哪张业务表由应用自行决定。
