# @kxed/game-core

用主时钟驱动游戏，按宿主状态调整音频和语言。这个包不依赖 PixiJS。画布接入见 [npm 示例](../../../docs/how-to/NPM-PACKAGES.md#最小接入示例)。

```bash
npm install @kxed/fluent@alpha @kxed/solid@alpha @kxed/game-core@alpha solid-js@^2.0.5 @solidjs/web@^2.0.5
```

## 主时钟

`createMasterClock({ platform })` 返回 `MasterClock`。先调用 `subscribe((dt, elapsed) => …)`，再 `start()`。两个时间值均以秒计。按 `dt` 计算移动距离，避免把运行速度绑在 60、90 或 120 帧的显示刷新率上。

| 情况 | 默认行为 |
| --- | --- |
| 启动和恢复 | 第一帧记录时间基准。单帧传入的 `dt` 最大 0.1 秒，`elapsed` 累加受限后的时间 |
| 监听器抛错 | 错误照常上报，时钟仍排下一帧 |
| 画质调整 | 初始 `high`。每 30 帧按钳制后的帧间隔采样，默认分界为 30、50 FPS，升档留出 5 FPS 余量。平台低内存事件会切到 `low` |
| 页面隐藏 | 自动暂停，重新可见时只恢复因隐藏而暂停的时钟。`pause` 和 `resume` 供业务单独控制 |
| 场景退出 | 调用 `subscribe` 返回的函数移除订阅。`stop` 停止调度，`dispose` 还会解除平台监听，释放后不再启动 |

## 音频解锁和中断恢复

把播放和设备状态交给 `AudioBackendAdapter`。`AudioController` 管理音量、手势和中断，未传 `backend` 时不会实际播放声音。下面的接线函数把解绑操作交给调用者。

```ts
import { createAudioController, type AudioBackendAdapter } from '@kxed/game-core'

export function mountAudio(backend: AudioBackendAdapter) {
  const audio = createAudioController({ backend })
  const unbind = audio.bindGestureUnlock()
  return {
    audio,
    async onStart(event: PointerEvent) {
      if (await audio.unlock({ restartIfPending: true, gesture: event })) {
        audio.play('opening', { track: 'bgm' })
      }
    },
    dispose() {
      unbind()
      audio.stopTrack('bgm')
      audio.dispose()
    },
  }
}
```

- `AudioBackendAdapter` 必须实现 `setMasterGain` 和 `setTrackGain`。`play` 请求里的 `volume` 只是调用方给的单声部音量，主音量、静音和分轨增益经这两个方法推送，由后端相乘。
- `play(id, options)` 默认使用 `sfx`。`bgm` 默认循环，`voice` 和 `sfx` 默认不循环。主音量和分轨音量限制在 0 到 1。`setHostMuted(true)`、主静音或切到后台都能把有效音量设为零，保留原有分轨设置。
- `bindGestureUnlock` 默认监听窗口。鼠标按下触发，触摸和笔抬起触发。`gestureUnlock.pointerTriggers` 可针对各设备选 `down`、`up`、`both` 或 `none`。`click` 和 `keydown` 单独监听，键盘长按的 `repeat` 事件会被忽略。`capture` 默认开启，监听挂在捕获阶段，内层调用 `stopPropagation()` 也能收到；`requireTrusted` 默认关闭。聚焦按钮上按 Enter 或空格时，`keydown` 与随后合成的 `click` 算同一次手势。
- 仅调用 `unlock()` 会复用在途尝试。后端仍未就绪时，托管监听收到新手势会重新解锁。主动调用要传 `restartIfPending: true`。同一手势请传相同原生事件、`nativeEvent` 包装事件、`changedTouches` 中的 `Touch` 或同一个自定义标识。默认伴随事件去重窗口为 500 毫秒。
- `unlock()` 被新手势、重新上锁或 `dispose()` 取代时返回 `false`。
- 成功后临时移除托管监听。平台中断通过 `subscribeInterruption` 或 `notifyInterrupted()` 通知控制器。回到前台恢复失败时重新进入 `locked` 并挂回监听。过期的尝试不会覆盖新结果。
- 同一目标和同一配置只绑定一套监听。每次绑定都要配对解绑。`dispose()` 清除全部监听和订阅，底层播放器的资源仍由应用关闭。

## 多语言文案

`createGameI18n` 在 [@kxed/fluent](../../fluent/README.md) 之上补充字体栈、宿主指定的文字方向和页面属性。文案用 FTL 编写，复数、数字和日期格式与服务端一致。

```ts
import { createGameI18n } from '@kxed/game-core'

const LOCALES: Record<string, () => Promise<{ default: string }>> = {
  en: () => import('./locales/en.ftl?raw'),
  hi: () => import('./locales/hi.ftl?raw'),
}

export const i18n = createGameI18n({
  initialLocale: 'en',
  resources: { en: 'loading = Loading...' },
  loader: async (tag) => (await LOCALES[tag]?.()) ?? null,
})
```

- `resources` 是首屏文案。有 `loader` 时默认在创建后异步补齐初始语言。需要自己捕获加载失败时，设置 `autoLoadInitial: false` 并等待 `setLocale`。
- `ready()` 表示完成了一次提交，或初始语言加载失败（此时只有首屏文案可用）。判断某种语言是否已加载用 `isLocaleLoaded(tag)`。同一语言的在途请求只发一次。
- `fontProfile()` 提供字体栈、方向、行高和字距。默认同步页面的 `lang`、`dir` 与字体变量，嵌入其他页面时可用 `applyDocumentAttributes: false` 关闭。
- 传入 `updates` 后，用 `restoreMessages()` 和 `updateMessages()` [换上服务端发布的文案](../../fluent/README.md#换上服务端发布的文案)，不必重新发布游戏。

只切换文字用 `await i18n.setLocale(tag)`。要同时替换语言图集时按[按语言加载图集](../../../docs/how-to/GAME-UI-MOTION-TEXT.md#按语言加载图集)调用 `prepare`。准备期间旧文案仍有效。较早的请求、已经提交过的结果和已释放实例的 `isStale()` 返回 `true`，`commit()` 返回 `false`。准备图集时可以先查 `isStale()`，作废了就不必继续。

## 连接宿主

`createGameBridge({ slug, … })` 复用 [Solid 子应用桥](../../solid/README.md#嵌入子应用)。等 `whenReady()` 后再读取玩家、语言、安全区和静音状态。`bindRuntime` 将时钟、声音、视口与异常上报接到桥上，返回解除绑定的函数。

| 任务 | 调用和边界 |
| --- | --- |
| 加载与对局 | `reportLoadingProgress` 只推进进度。`loadingFinished`、`gameplayStart`、`gameplayStop` 和 `quit` 记录阶段，重复调用可能返回 `false`。`loadingFinished` 不等待加载进度上报 |
| 玩家存储 | `storage` 隔离游戏和账号，持久化不可用时退回内存。读写云端的规则见[云端存档](#云端存档)。`getSessionTicket` 只在内存缓存，按 `mode` 与 `periodId` 隔离并默认提前 30 秒刷新。切换账号时，在途的票据请求返回后不写入新账号的缓存。独立运行或获取失败返回 `null` |
| 成绩和事件 | `submitScore` 与 `reportMilestone` 提交客户端声明并解析服务端返回的名次、个人最佳、解锁项与邦战队增量。独立运行返回 `accepted: false`。收到宿主回复也不能据此自行发奖，服务端仍需校验。`trackEvent` 放行默认生命周期与社交营销事件白名单 |
| 榜单与激励 | `getDailyConfig`、`queryLeaderboard`（区分真实玩家 `kind: 'player'` 与不占名次的系统目标分 `kind: 'system'`）、`setRegionState`、`getRewardPolicy`、`requestReward`（`idempotencyKey` 必填且仅认后端返回的 `grantToken`）、`checkRewardStatus`、`openAuth` 与 `onRewardGranted` 均在独立运行模式下安全降级 |
| 分享和反馈 | `share` 严格核对宿主返回，取消返回 `{ shared: false, method: 'cancelled' }`，旧宿主无返回值按未分享处理（`method: 'none'`），且不透传发放凭证；`openLocalePicker` 请求宿主切换语言，`reportError` 对重复错误限频。退出时调用 `dispose` |

### 排行榜与激励

下面的写法取榜单，再为复活申请一次奖励。参数取自[社交协议用例](tests/bridge_social.test.ts)。

```ts
import type { GameBridge } from '@kxed/game-core'

export async function revive(bridge: GameBridge, playSessionId: string) {
  const board = await bridge.queryLeaderboard({ scope: 'global', period: 'daily', aroundScore: 900 })
  const reward = await bridge.requestReward({
    placement: 'revive',
    playSessionId,
    idempotencyKey: `${playSessionId}:revive:1`,
  })
  return { board, granted: reward.status === 'granted' }
}
```

`idempotencyKey` 为空会抛 `RangeError`。同一次复活重试时用同一个值，下一次复活换一个值。榜单里 `kind: 'system'` 的条目是目标分，没有名次。

### 云端存档

登录玩家的 `storage` 经宿主同步到云端。游客、独立运行和宿主没有开放存储能力（403）时只用本地存储。启动读档用 `load`，它能分清没有存档和读取失败：

```ts
const save = await bridge.storage.load<{ level: number }>('progress')
if (save.status === 'unavailable') {
  // 提示玩家重试，再次调用 load；save.local 是可能过期的本地副本
} else {
  start(save.status === 'found' ? save.value.level : 1)
}
```

- `get` 在读取失败时返回本地副本或 `null`，不报告失败。
- 某个键读取失败后，对它的写入只留在本地，直到 `load` 或 `get` 重新读到云端。云端有值时以云端为准，期间的本地写入作废。云端没有值时补推本地写入。
- `set`、`remove`、`clear` 返回是否已同步到云端。宿主抛错或返回 `{ ok: false }` 都算失败，内容记入待同步，下次读写同一个键时补推。`flush()` 补推当前账号的全部待同步内容，适合在一局结束或暂停时调用。SDK 不自动重试。
- 待同步记录只在内存里。重新打开游戏后，云端有值就用云端的，云端没有值时补推本地副本。曾经同步过、后来在别处删除的键返回没有存档，不再读出本地旧副本。

故障排查可复用[音频中断](tests/audio_unlock_recovery.test.ts)、[手势去重](tests/audio_gesture_dedupe.test.ts)、[语言加载](tests/i18n.test.ts)、[宿主桥](tests/bridge.test.ts)、[分享回归](tests/bridge_share.test.ts)和[社交协议](tests/bridge_social.test.ts)用例。
