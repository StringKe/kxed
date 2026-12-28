import type { KxedBrowser } from '#runtime/behavior/contract'
import type { AlpineMagics, Component } from '#runtime/behavior/alpine'

interface CountdownState {
  text: string
  init(): void
  destroy(): void
}

// 截止时刻与格式读 data-kxed-deadline 与 data-kxed-format，morph 换掉截止时刻后下一秒即按新值计算；
// 每个截止时刻归零时发一次 data-kxed-finish 声明的动作；挂载时已到期的不发，服务端渲染的就是结束态。
export function countdown(kxed: KxedBrowser): Component<CountdownState> {
  let self: CountdownState & AlpineMagics
  let root: HTMLElement
  let timer: ReturnType<typeof setInterval> | undefined
  let finished: number | undefined
  const tick = () => {
    const deadline = Number(root.dataset.kxedDeadline)
    if (!Number.isFinite(deadline)) return
    const left = Math.max(0, deadline - Date.now())
    self.text = formatRemaining(left, root.dataset.kxedFormat || 'HH:mm:ss')
    if (left > 0 || finished === deadline) return
    finished = deadline
    if (timer === undefined) return
    const action = root.dataset.kxedFinish
    if (action) void kxed.send(action).catch(() => {})
  }
  return {
    text: '',
    init() {
      self = this
      root = this.$el
      self.text = root.textContent || ''
      tick()
      timer = setInterval(tick, 1000)
    },
    destroy() {
      clearInterval(timer)
    },
  }
}

// 与 sdui 的 format_remaining 同一套规则：出现 D 时 HH 只取一天之内的小时，否则 HH 累计全部小时。
export function formatRemaining(left: number, pattern: string) {
  const total = Math.floor(left / 1000)
  const pad = (value: number) => (value < 10 ? '0' : '') + value
  const hours = pattern.indexOf('D') >= 0 ? Math.floor((total % 86400) / 3600) : Math.floor(total / 3600)
  return pattern
    .split('HH')
    .join(pad(hours))
    .split('mm')
    .join(pad(Math.floor((total % 3600) / 60)))
    .split('ss')
    .join(pad(total % 60))
    .split('D')
    .join(String(Math.floor(total / 86400)))
}
