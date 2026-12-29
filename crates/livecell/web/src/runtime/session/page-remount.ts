import type { KxedInteractions } from './interactions'
import type { WireUpdate } from '#runtime/protocol/index'
import type { TransportManager } from '#runtime/transport/manager'
import { LivecellHttpError, rejectedBeforeExecution } from '#runtime/transport/http'
import { LivecellTimeoutError } from '#runtime/transport/command-deadline'
import type { KxedHooks } from '#runtime/behavior/hooks'
import type { CommandPump } from './command-pump'
import { LivecellRemountError, reportError } from '#runtime/protocol/errors'
import { announceExpired } from './expired-notice'
import { captureFormState, captureViewport, restoreLimits, restoreViewport, type CapturedViewport, type RestoreLimits } from './page-restore'
import type { LivecellPageState } from './page-state'

// 预算只统计结构性失败的重挂，成功重置计数；WS 重连退避永远不熄火命令泵。暂时不可达（429、502、503、504、网络中断与超时）按 Retry-After 与封顶退避一直重试，否则节点崩溃或网络中断几十秒就让页面永久过期。
const MAX_FAILED_REMOUNTS = 3
const FAILED_REMOUNT_WINDOW_MS = 60_000
const RETRY_BASE_MS = 500
const MAX_TRANSIENT_DELAY_MS = 30_000

// 重挂由服务端 MountReason::Remount 保护，重发安全：网关错误、网络中断与超时都只说明暂时到不了服务端。
function remountUnreachable(error: unknown) {
  if (error instanceof LivecellHttpError) return error.status === 502 || error.status === 503 || error.status === 504 || rejectedBeforeExecution(error)
  return error instanceof TypeError || error instanceof LivecellTimeoutError
}

export interface RemountHost {
  hooks: KxedHooks
  state: LivecellPageState
  pump: CommandPump
  interactions: KxedInteractions
  transports: TransportManager
  abortUploads(): void
}

// 浏览器恢复流程：收到 Effect::Remount -> 暂停命令泵（只放行 remount）-> 中止在途上传 -> 抓取 store 快照与 DOM 脏值 -> 以 ClientKind::Remount 重新挂载 -> 应用新 page 后恢复焦点/选区/滚动并重启 transport。
// 无快照或抓取失败降级为无表单态 remount，不得死循环。
export class RemountController {
  readonly #failures: number[] = []
  #transient = 0
  readonly #waiters: ((restored: boolean) => void)[] = []
  #eventId = ''
  #attempt = 0
  #active = false
  #budgetNotified = false
  #retryTimer: number | null = null
  #viewport: CapturedViewport | null = null
  #truncated: string[] = []
  #storeTruncated = false
  #restored = 0
  #sent: WireUpdate[] = []
  #proof: string | undefined
  // 结果未知的重挂：服务端可能已建好新 page 并保存了回执，按原 event_id 与原快照重发才能取回它。
  #resend: { eventId: string; updates: WireUpdate[]; proof: string | undefined } | null = null
  readonly #host: RemountHost
  readonly #jitter: () => number

  constructor(host: RemountHost, jitter: () => number = Math.random) {
    this.#host = host
    this.#jitter = jitter
    host.hooks.core('message.sent', (detail) => {
      const message = detail as { kind?: string; event_id?: string } | null
      if (message?.kind === 'remount' && typeof message.event_id === 'string') this.#eventId = message.event_id
    })
    host.hooks.core('message.completed', (detail) => this.#settle(detail, true))
    host.hooks.core('message.failed', (detail) => this.#settle(detail, false))
  }

  async #begin(attempt: number) {
    this.#host.pump.pauseForRemount()
    // transports.stop() 中止的在途命令不会再有结算，留在 active 会把 remount 命令挡在队列后面直到超时。
    const inflight = this.#host.pump.activeEventId()
    if (inflight) this.#host.pump.failActive(inflight, new LivecellRemountError(true), false)
    this.#host.abortUploads()
    // 中止 WS 等待：当前 socket 绑定重挂前的 page token，留着只会触发过期 token 重连与断连噪音。
    this.#host.transports.stop()
    const pending = this.#host.interactions.flushPendingTimers()
    this.#viewport = captureViewport(this.#host.state.root())
    const limits = await this.#resolveLimits()
    if (this.#host.state.closed || this.#attempt !== attempt) return
    // 无快照或抓取失败也要能重挂：captureFormState 对缺失的 store 与控件一律降级为空集。
    const resend = this.#resend
    if (resend) {
      this.#sent = resend.updates
      this.#proof = resend.proof
    } else {
      const root = this.#host.state.root()
      this.#proof = root?.querySelector<HTMLElement>('[data-livecell-recovery-proof]')?.dataset.livecellRecoveryProof
      const capture = captureFormState(root, pending, limits)
      this.#truncated = capture.truncated
      this.#storeTruncated = capture.storeTruncated
      this.#sent = capture.updates
      if (capture.truncated.length > 0 || capture.storeTruncated) window.dispatchEvent(new CustomEvent('livecell:restore-truncated', { detail: { paths: capture.truncated, store: capture.storeTruncated } }))
    }
    this.#restored = this.#sent.length
    // enqueue 的 promise 只用来观察「命令根本没发出去」；成功与失败都由 settle 收口，用 await 串联会让返回值等在一个已经没人 resolve 的 waiter 上。
    this.#host.pump
      .enqueue({
        scope: this.#host.state.page,
        target: window.location.pathname + window.location.search,
        payload: this.#proof ? { recovery_proof: this.#proof } : {},
        kind: 'remount',
        loading: this.#host.state.root(),
        replace: false,
        operation: 'batch',
        dispatch: { kind: 'remount', transport: 'post', updates: this.#sent, calls: [] },
        preferredTransport: 'post',
        resendEventId: resend?.eventId,
      })
      .then(undefined, () => this.#abandon(attempt))
  }

  // 命令在发出前就被拒绝（drain、页面切换、remount 态拒绝）时没有 message.failed 可用，必须在这里复位 active，否则后续所有重挂请求都等在这次永远不结算的重挂上。
  #abandon(attempt: number) {
    if (!this.#active || this.#attempt !== attempt) return
    this.#eventId = ''
    this.#active = false
    this.#recordFailure()
    const restartPush = this.#host.state.pushTransport !== 'sse' && this.#host.state.pushTransport !== 'webtransport'
    this.#host.pump.resumeFromRemount(restartPush)
    if (restartPush && !this.#host.state.detached) this.#host.transports.start(this.#host.state.pushTransport)
    this.#resolveWaiters(false)
    this.#scheduleRetry()
  }

  #settle(detail: unknown, success: boolean) {
    const eventId = (detail as { eventId?: string } | null)?.eventId
    if (!this.#eventId || eventId !== this.#eventId) return
    this.#eventId = ''
    this.#active = false
    this.#resend = null
    if (success) {
      this.#failures.length = 0
      this.#transient = 0
      this.#budgetNotified = false
      restoreViewport(this.#host.state.root(), this.#viewport)
      this.#host.pump.resumeFromRemount()
      this.#resolveWaiters(true)
      window.dispatchEvent(new CustomEvent('livecell:remounted', { detail: { restored: this.#restored, truncated: this.#truncated, store: this.#storeTruncated } }))
      return
    }
    const error = (detail as { error?: unknown } | null)?.error
    const transient = remountUnreachable(error)
    if (transient) this.#resend = { eventId, updates: this.#sent, proof: this.#proof }
    else this.#recordFailure()
    // 失败也要解除 'remount' 态：卡死在暂停比失败更糟。'fatal' 态（超时/morph 恢复已接管）只能靠 WS 重连握手解除，这里确保 transport 一定在重连路上。
    const restartPush = this.#host.state.pushTransport !== 'sse' && this.#host.state.pushTransport !== 'webtransport'
    this.#host.pump.resumeFromRemount(restartPush)
    if (restartPush && !this.#host.state.detached) this.#host.transports.start(this.#host.state.pushTransport)
    if (transient) this.#scheduleTransientRetry(error instanceof LivecellHttpError ? error.retryAfterMs : 0)
    else this.#scheduleRetry()
    this.#resolveWaiters(false)
  }

  async #resolveLimits(): Promise<RestoreLimits> {
    try {
      const capabilities = await this.#host.transports.capabilities()
      return restoreLimits(capabilities.limits?.operations, capabilities.limits?.request_bytes)
    } catch {
      return restoreLimits()
    }
  }

  #recordFailure() {
    this.#failures.push(Date.now())
    this.#pruneFailures()
  }

  #pruneFailures() {
    const threshold = Date.now() - FAILED_REMOUNT_WINDOW_MS
    while (this.#failures.length > 0 && this.#failures[0] < threshold) this.#failures.shift()
  }

  #scheduleRetry() {
    if (this.#failures.length >= MAX_FAILED_REMOUNTS) return
    const backoff = RETRY_BASE_MS * 2 ** (this.#failures.length - 1)
    this.#retryAfter(Math.round(backoff * (0.5 + this.#jitter() / 2)))
  }

  // 节点崩溃后整批页面同时重挂：Retry-After 是下限，再叠加 full jitter 把它们错开。
  #scheduleTransientRetry(retryAfterMs: number) {
    const backoff = RETRY_BASE_MS * 2 ** Math.min(this.#transient, 6)
    this.#transient += 1
    this.#retryAfter(Math.min(Math.round(retryAfterMs + backoff * this.#jitter()), MAX_TRANSIENT_DELAY_MS))
  }

  #retryAfter(ms: number) {
    if (this.#host.state.closed) return
    if (this.#retryTimer !== null) window.clearTimeout(this.#retryTimer)
    this.#retryTimer = window.setTimeout(() => {
      this.#retryTimer = null
      void this.request()
    }, ms)
  }

  #resolveWaiters(restored: boolean) {
    for (const resolve of this.#waiters.splice(0)) resolve(restored)
  }

  retryingTransient(): boolean {
    return this.#resend !== null && this.#retryTimer !== null && !this.#host.state.closed
  }

  // 页面关闭后结算进行中的重挂：调用方先把 state 转到 failed 或 dropped，之后的 request 一律返回 false。
  stop() {
    if (this.#retryTimer !== null) {
      window.clearTimeout(this.#retryTimer)
      this.#retryTimer = null
    }
    this.#resolveWaiters(false)
    this.#active = false
    this.#eventId = ''
  }

  async request(): Promise<boolean> {
    if (this.#host.state.closed) return false
    // 并发的请求方（上传 Gone、revision 分叉、服务端信号）等同一次重挂的结论，而不是各自当作失败。
    // 暂时失败的退避期内同样只登记：死 page 的 connect 与命令都会回 Remount 信号，提前发送会绕过退避。
    if (this.#active || (this.#resend && this.#retryTimer !== null)) return new Promise<boolean>((resolve) => this.#waiters.push(resolve))
    this.#pruneFailures()
    if (this.#failures.length >= MAX_FAILED_REMOUNTS) {
      if (!this.#budgetNotified) {
        this.#budgetNotified = true
        reportError(new Error('Livecell remount budget exhausted'))
        announceExpired('remount')
      }
      return false
    }
    if (this.#retryTimer !== null) {
      window.clearTimeout(this.#retryTimer)
      this.#retryTimer = null
    }
    this.#active = true
    this.#eventId = ''
    this.#viewport = null
    this.#truncated = []
    this.#storeTruncated = false
    this.#restored = 0
    const attempt = ++this.#attempt
    // waiter 必须先于任何 await 建好：settle 走 hooks 同步触发，晚一步注册就永远等不到结果。
    const settled = new Promise<boolean>((resolve) => this.#waiters.push(resolve))
    try {
      await this.#begin(attempt)
    } catch (error) {
      // 抓取或中止阶段抛错时命令泵已暂停：不复位就永远停在 'remount' 态。
      reportError(error)
      this.#abandon(attempt)
    }
    return settled
  }
}
