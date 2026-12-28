import type { ActiveCommand, KxedCapabilities } from '#runtime/protocol/index'

// 单段探测期限：WS 等接收确认、HTTP 首发到重放、QUERY 首段都按它计时。
export const COMMAND_TIMEOUT_MS = 8000
const MAX_POST_REPLAYS = 1
// 服务端最坏应答是等页锁与执行各一个 command_timeout，外加 mount 判定余量与网络往返。
const SERVER_BUDGET_MARGIN_MS = 2000

export class LivecellTimeoutError extends Error {
  constructor() {
    super('Livecell command timed out')
    this.name = 'LivecellTimeoutError'
  }
}

export function claimPostReplay(command: ActiveCommand) {
  if (command.transport !== 'http' || command.replayCount >= MAX_POST_REPLAYS) return false
  command.replayCount += 1
  return true
}

// 服务端经 capability 下发 command_timeout，浏览器据此给每条命令留够服务端的最坏应答时间。
// 首条命令发出时取一次，失败后的下一条命令再取；未下发 command_timeout_ms 时 remaining 为 null，沿用固定 8s 节拍。
export class CommandDeadline {
  readonly #capabilities: () => Promise<KxedCapabilities>
  // 单调时钟：期限只比较差值，系统时钟回拨时 Date.now() 会让剩余预算虚增、队列停很久。
  readonly #now: () => number
  #timeout: number | null = null
  #requested = false

  constructor(capabilities: () => Promise<KxedCapabilities>, now: () => number = () => performance.now()) {
    this.#capabilities = capabilities
    this.#now = now
  }

  prepare() {
    if (this.#requested) return
    this.#requested = true
    // 取不到 capability 只影响期限精度，命令照常按固定节拍执行。
    void Promise.resolve()
      .then(() => this.#capabilities())
      .then(
        (capabilities) => {
          const timeout = capabilities.limits?.command_timeout_ms
          if (timeout) this.#timeout = timeout
        },
        () => {
          this.#requested = false
        },
      )
  }

  started() {
    return this.#now()
  }

  // rounds 是预算里留给服务端的 command_timeout 轮数，默认按等锁与执行各一轮。
  remaining(command: ActiveCommand, rounds = 2): number | null {
    return this.#timeout === null ? null : command.sentAt + rounds * this.#timeout + SERVER_BUDGET_MARGIN_MS - this.#now()
  }
}
