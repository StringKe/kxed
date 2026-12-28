import { COMMAND_TIMEOUT_MS } from './command-deadline'
import type { KxedCapabilities, WireMessage } from '#runtime/protocol/index'
import { GetTransport } from './get'
import { HttpChannel, LivecellHttpError, LivecellResponseFormatError, rejectedBeforeExecution } from './http'
import { PostTransport } from './post'
import { QueryTransport } from './query'
import { SsePushTransport, type PushPageCredentials, type PushTransportMode, type SsePushLifecycle } from './sse-push'
import type { TransportFailure, TransportReceiver } from './types'
import { WebSocketTransport, type WebSocketLifecycle } from './websocket'

export interface PushTransportOptions {
  credentials: () => PushPageCredentials
  sseLifecycle: SsePushLifecycle
}

export type SyncPushResult = 'stopped' | 'started_ws' | 'started_sse' | 'rebound_sse' | 'rebind_ws' | 'unchanged'

// 只对服务端在执行前拒绝的 429 与 503 + Retry-After 做有界抖动重试；
// 其他 5xx 与 408 可能发生在 handler 写出副作用之后，重发会重复执行。
const MAX_POST_RETRIES = 2
const RETRY_DELAYS_MS = [250, 750]
// 服务端给的 Retry-After 是下限，单次封顶且累计等待不越过单段 8s 期限：更长的等待只会让这一段先超时。
const MAX_RETRY_AFTER_MS = 5000

export class TransportManager {
  readonly #receive: TransportReceiver
  readonly #fail: TransportFailure
  readonly #jitter: () => number
  readonly #sleep: (ms: number) => Promise<void>
  readonly #now: () => number
  readonly #get: GetTransport
  readonly #postTransport: PostTransport
  readonly #queryTransport: QueryTransport
  readonly #websocket: WebSocketTransport
  readonly #ssePush: SsePushTransport | null
  #mode: PushTransportMode = 'websocket'
  readonly #backoffs = new Map<string, () => void>()

  constructor(endpoint: () => string, receive: TransportReceiver, fail: TransportFailure, lifecycle: WebSocketLifecycle, jitter: () => number = Math.random, sleep: (ms: number) => Promise<void> = delay, now: () => number = () => performance.now(), push?: PushTransportOptions) {
    this.#receive = receive
    this.#fail = fail
    this.#jitter = jitter
    this.#sleep = sleep
    this.#now = now
    const http = new HttpChannel(endpoint)
    this.#get = new GetTransport(http)
    this.#postTransport = new PostTransport(http)
    this.#queryTransport = new QueryTransport(http)
    this.#websocket = new WebSocketTransport(endpoint, receive, lifecycle)
    this.#ssePush = push ? new SsePushTransport(push.credentials, receive, push.sseLifecycle) : null
  }

  async #deliver(message: WireMessage, response: Promise<unknown>) {
    try {
      await this.#receive(await response)
    } catch (error) {
      this.#fail(message.event_id, error)
    }
  }

  async #deliverPost(message: WireMessage, response: Promise<unknown>) {
    const deadline = this.#now() + COMMAND_TIMEOUT_MS
    for (let attempt = 0; ; attempt += 1) {
      try {
        await this.#receive(await response)
        return
      } catch (error) {
        const wait = this.#retryDelay(error, attempt, deadline)
        if (wait === null) {
          // 重试已经用尽、等不进命令期限或失败是确定性的：HTTP 状态错误与 2xx 非 JSON 都必须显式失败，静默返回会一路挂到 8s commandTimeout 再进 'fatal'。abort 与其他命令的网络断开交给 commandTimeout 重放；
          // 重挂的网络断开（fetch 抛 TypeError）立即交给重挂退避，不空等两轮命令期限。
          if (error instanceof LivecellHttpError || error instanceof LivecellResponseFormatError || (message.kind === 'remount' && error instanceof TypeError)) this.#fail(message.event_id, error)
          return
        }
        if (!(await this.#backoff(message.event_id, wait))) return
        response = this.#postTransport.replay(message)
      }
    }
  }

  #retryDelay(error: unknown, attempt: number, deadline: number): number | null {
    if (!rejectedBeforeExecution(error)) return null
    const wait = rejectionRetryDelay(attempt, error.retryAfterMs, this.#jitter)
    return wait && this.#now() + wait < deadline ? wait : null
  }

  // 等待中的命令可能已被 commandTimeout 判失败或随 transport 重启作废：取消后醒来不再重发。
  #backoff(eventId: string, ms: number): Promise<boolean> {
    this.#backoffs.get(eventId)?.()
    return new Promise((resolve) => {
      let settled = false
      const finish = (proceed: boolean) => {
        if (settled) return
        settled = true
        if (this.#backoffs.get(eventId) === cancel) this.#backoffs.delete(eventId)
        resolve(proceed)
      }
      const cancel = () => finish(false)
      this.#backoffs.set(eventId, cancel)
      void this.#sleep(ms).then(() => finish(true))
    })
  }

  pushMode(): PushTransportMode {
    return this.#mode
  }

  start(mode: PushTransportMode = this.#mode) {
    this.#mode = mode
    if (mode === 'none') {
      this.#websocket.stop()
      this.#ssePush?.stop()
      return
    }
    if (mode === 'websocket') {
      this.#ssePush?.stop()
      this.#websocket.start()
      return
    }
    this.#websocket.stop()
    this.#ssePush?.start(mode)
  }

  syncPush(mode: PushTransportMode, pageChanged: boolean): SyncPushResult {
    if (mode === 'none') {
      this.#mode = 'none'
      this.#websocket.stop()
      this.#ssePush?.stop()
      return 'stopped'
    }
    if (mode !== this.#mode) {
      this.#mode = mode
      if (mode === 'websocket') {
        this.#ssePush?.stop()
        this.#websocket.start()
        return 'started_ws'
      }
      this.#websocket.stop()
      this.#ssePush?.start(mode)
      return 'started_sse'
    }
    if (pageChanged) {
      if (mode === 'sse' || mode === 'webtransport') {
        void this.#ssePush?.rebindPage(mode)
        return 'rebound_sse'
      }
      return 'rebind_ws'
    }
    if ((mode === 'sse' || mode === 'webtransport') && this.#ssePush && !this.#ssePush.isActive()) {
      this.#ssePush.start(mode)
      return 'started_sse'
    }
    return 'unchanged'
  }

  stop() {
    for (const cancel of this.#backoffs.values()) cancel()
    this.#postTransport.stop()
    this.#queryTransport.stop()
    this.#websocket.stop()
    this.#ssePush?.stop()
  }

  capabilities(refresh = false): Promise<KxedCapabilities> {
    return this.#get.capabilities(refresh)
  }

  post(message: WireMessage) {
    return this.#deliverPost(message, this.#postTransport.send(message))
  }

  replayPost(message: WireMessage) {
    this.#backoffs.get(message.event_id)?.()
    return this.#deliverPost(message, this.#postTransport.replay(message))
  }

  cancelPost(eventId: string) {
    this.#backoffs.get(eventId)?.()
    this.#postTransport.cancel(eventId)
  }

  query(message: WireMessage) {
    return this.#deliver(message, this.#queryTransport.send(message))
  }

  websocketReady() {
    return this.#websocket.ready()
  }

  websocketState() {
    return this.#websocket.currentState()
  }

  websocketDegraded() {
    return this.#websocket.isDegraded()
  }

  websocketMarkReady() {
    return this.#websocket.markReady()
  }

  websocketRebind() {
    return this.#websocket.rebind()
  }

  websocketSend(message: WireMessage) {
    return this.#websocket.send(message)
  }

  websocketAbandon() {
    this.#websocket.abandon()
  }
}

// POST 的 429 与 503 + Retry-After、WebSocket 的 busy 回执共用同一节拍；attempt 用尽时返回 0。
export function rejectionRetryDelay(attempt: number, retryAfterMs: number, jitter: () => number): number {
  if (attempt >= MAX_POST_RETRIES) return 0
  const backoff = Math.round(RETRY_DELAYS_MS[attempt] * (0.75 + jitter() / 2))
  return Math.max(backoff, Math.min(retryAfterMs, MAX_RETRY_AFTER_MS))
}

function delay(ms: number) {
  return new Promise<void>((resolve) => setTimeout(resolve, ms))
}
