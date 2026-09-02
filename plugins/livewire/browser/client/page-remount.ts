import type { KxedInteractions } from '../dom/interactions'
import type { TransportManager } from '../transports'
import type { KxedHooks } from '../extensions'
import type { CommandPump } from './command-pump'
import { captureFormState, captureViewport, restoreLimits, restoreViewport, type CapturedViewport, type RestoreLimits } from './page-restore'
import type { LivewirePageState } from './page-state'

// 预算只统计失败的重挂：成功的重挂重置计数。结构性放弃在这里发生，
// WS 重连退避永远不熄火命令泵。
const MAX_FAILED_REMOUNTS = 3
const FAILED_REMOUNT_WINDOW_MS = 60_000
const RETRY_BASE_MS = 500

export interface RemountHost {
  hooks: KxedHooks
  state: LivewirePageState
  pump: CommandPump
  interactions: KxedInteractions
  transports: TransportManager
  abortUploads(): void
}

// 浏览器恢复流程：收到 Effect::Remount -> 暂停命令泵（只放行 remount）-> 中止在途上传
// -> 抓取 store 快照与 DOM 脏值 -> 以 ClientKind::Remount 重新挂载 -> 应用新 page 后
// 恢复焦点/选区/滚动并重启 transport。无快照或抓取失败降级为无表单态 remount，不得死循环。
export class RemountController {
  private readonly failures: number[] = []
  private readonly waiters: ((restored: boolean) => void)[] = []
  private eventId = ''
  private active = false
  private stopped = false
  private budgetNotified = false
  private retryTimer: number | null = null
  private viewport: CapturedViewport | null = null
  private truncated: string[] = []
  private restored = 0

  constructor(private readonly host: RemountHost) {
    host.hooks.core('message.sent', (detail) => {
      const message = detail as { kind?: string; event_id?: string } | null
      if (message?.kind === 'remount' && typeof message.event_id === 'string') this.eventId = message.event_id
    })
    host.hooks.core('message.completed', (detail) => this.settle(detail, true))
    host.hooks.core('message.failed', (detail) => this.settle(detail, false))
  }

  stop() {
    this.stopped = true
    if (this.retryTimer !== null) {
      window.clearTimeout(this.retryTimer)
      this.retryTimer = null
    }
    this.resolveWaiters(false)
    this.active = false
    this.eventId = ''
  }

  async request(): Promise<boolean> {
    if (this.stopped || this.active) return false
    this.pruneFailures()
    if (this.failures.length >= MAX_FAILED_REMOUNTS) {
      if (!this.budgetNotified) {
        this.budgetNotified = true
        window.dispatchEvent(new CustomEvent('livewire:error', { detail: new Error('Livewire remount budget exhausted') }))
      }
      return false
    }
    if (this.retryTimer !== null) {
      window.clearTimeout(this.retryTimer)
      this.retryTimer = null
    }
    this.active = true
    this.eventId = ''
    this.viewport = null
    this.truncated = []
    this.restored = 0
    this.host.pump.pauseForRemount()
    this.host.abortUploads()
    // 中止 WS 等待：旧 socket 挂在旧 page token 上，留着只会触发旧 token 重连与断连噪音。
    this.host.transports.stop()
    const pending = this.host.interactions.flushPendingTimers()
    this.viewport = captureViewport(this.host.state.root())
    const limits = await this.resolveLimits()
    // 无快照或抓取失败也要能重挂：captureFormState 对缺失的 store 与控件一律降级为空集。
    const capture = captureFormState(this.host.state.root(), pending, limits)
    this.truncated = capture.truncated
    this.restored = capture.updates.length
    if (capture.truncated.length > 0) window.dispatchEvent(new CustomEvent('livewire:restore-truncated', { detail: { paths: capture.truncated } }))
    await this.host.pump.enqueue({
      scope: this.host.state.page,
      target: window.location.pathname + window.location.search,
      payload: {},
      kind: 'remount',
      loading: this.host.state.root(),
      replace: false,
      operation: 'batch',
      dispatch: { kind: 'remount', transport: 'post', updates: capture.updates, calls: [] },
      preferredTransport: 'post',
    })
    return new Promise((resolve) => this.waiters.push(resolve))
  }

  private settle(detail: unknown, success: boolean) {
    const eventId = (detail as { eventId?: string } | null)?.eventId
    if (!this.eventId || eventId !== this.eventId) return
    this.eventId = ''
    this.active = false
    if (success) {
      this.failures.length = 0
      this.budgetNotified = false
      restoreViewport(this.host.state.root(), this.viewport)
      this.host.pump.resumeFromRemount()
      this.resolveWaiters(true)
      window.dispatchEvent(new CustomEvent('livewire:remounted', { detail: { restored: this.restored, truncated: this.truncated } }))
      return
    }
    this.recordFailure()
    // 失败也要解除 'remount' 态：卡死在暂停比失败更糟。'fatal' 态（超时/morph 恢复
    // 已接管）只能靠 WS 重连握手解除，这里确保 transport 一定在重连路上。
    this.host.pump.resumeFromRemount()
    this.host.transports.start()
    this.resolveWaiters(false)
    this.scheduleRetry()
  }

  private async resolveLimits(): Promise<RestoreLimits> {
    try {
      const capabilities = await this.host.transports.capabilities()
      return restoreLimits(capabilities.limits?.operations, capabilities.limits?.request_bytes)
    } catch {
      return restoreLimits()
    }
  }

  private recordFailure() {
    this.failures.push(Date.now())
    this.pruneFailures()
  }

  private pruneFailures() {
    const threshold = Date.now() - FAILED_REMOUNT_WINDOW_MS
    while (this.failures.length > 0 && this.failures[0] < threshold) this.failures.shift()
  }

  private scheduleRetry() {
    if (this.stopped || this.failures.length >= MAX_FAILED_REMOUNTS) return
    if (this.retryTimer !== null) window.clearTimeout(this.retryTimer)
    this.retryTimer = window.setTimeout(
      () => {
        this.retryTimer = null
        void this.request()
      },
      RETRY_BASE_MS * 2 ** (this.failures.length - 1),
    )
  }

  private resolveWaiters(restored: boolean) {
    for (const resolve of this.waiters.splice(0)) resolve(restored)
  }
}
