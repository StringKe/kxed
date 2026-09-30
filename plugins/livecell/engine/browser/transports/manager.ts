import type { KxedCapabilities, WireMessage } from '../protocol'
import { GetTransport } from './get'
import { HttpChannel, LivecellHttpError, LivecellResponseFormatError } from './http'
import { PostTransport } from './post'
import { QueryTransport } from './query'
import type { TransportFailure, TransportReceiver } from './types'
import { WebSocketTransport, type WebSocketLifecycle } from './websocket'

// 只对服务端在执行前拒绝的 429 与 503 + Retry-After 做有界抖动重试；
// 其他 5xx 与 408 可能发生在 handler 写出副作用之后，重发会重复执行。
const MAX_POST_RETRIES = 2
const RETRY_DELAYS_MS = [250, 750]
// 服务端给的 Retry-After 是下限，但等待不超过命令 8s 超时的一部分：更长的等待只会让命令先超时。
const MAX_RETRY_AFTER_MS = 5000

export class TransportManager {
  private readonly get: GetTransport
  private readonly postTransport: PostTransport
  private readonly queryTransport: QueryTransport
  private readonly websocket: WebSocketTransport

  constructor(
    endpoint: () => string,
    private readonly receive: TransportReceiver,
    private readonly fail: TransportFailure,
    lifecycle: WebSocketLifecycle,
    private readonly jitter: () => number = Math.random,
    private readonly sleep: (ms: number) => Promise<void> = delay,
  ) {
    const http = new HttpChannel(endpoint)
    this.get = new GetTransport(http)
    this.postTransport = new PostTransport(http)
    this.queryTransport = new QueryTransport(http)
    this.websocket = new WebSocketTransport(endpoint, receive, lifecycle)
  }

  start() {
    this.websocket.start()
  }

  stop() {
    this.postTransport.stop()
    this.queryTransport.stop()
    this.websocket.stop()
  }

  capabilities(refresh = false): Promise<KxedCapabilities> {
    return this.get.capabilities(refresh)
  }

  post(message: WireMessage) {
    return this.deliverPost(message, this.postTransport.send(message))
  }

  replayPost(message: WireMessage) {
    return this.deliverPost(message, this.postTransport.replay(message))
  }

  cancelPost(eventId: string) {
    this.postTransport.cancel(eventId)
  }

  query(message: WireMessage) {
    return this.deliver(message, this.queryTransport.send(message))
  }

  websocketReady() {
    return this.websocket.ready()
  }

  websocketState() {
    return this.websocket.currentState()
  }

  websocketDegraded() {
    return this.websocket.isDegraded()
  }

  websocketMarkReady() {
    return this.websocket.markReady()
  }

  websocketSend(message: WireMessage) {
    return this.websocket.send(message)
  }

  private async deliver(message: WireMessage, response: Promise<unknown>) {
    try {
      await this.receive(await response)
    } catch (error) {
      this.fail(message.event_id, error)
    }
  }

  private async deliverPost(message: WireMessage, response: Promise<unknown>) {
    for (let attempt = 0; ; attempt += 1) {
      try {
        await this.receive(await response)
        return
      } catch (error) {
        if (await this.settlePostFailure(message, error, attempt)) return
        response = this.postTransport.replay(message)
      }
    }
  }

  private async settlePostFailure(message: WireMessage, error: unknown, attempt: number): Promise<boolean> {
    if (error instanceof LivecellHttpError && rejectedBeforeExecution(error) && attempt < MAX_POST_RETRIES) {
      const backoff = Math.round(RETRY_DELAYS_MS[attempt] * (0.75 + this.jitter() / 2))
      await this.sleep(Math.max(backoff, Math.min(error.retryAfterMs, MAX_RETRY_AFTER_MS)))
      return false
    }
    // 走到这里说明重试已经用尽或失败是确定性的：HTTP 状态错误与 2xx 非 JSON 都必须显式失败，
    // 静默返回会一路挂到 8s commandTimeout 再进 'fatal'。abort 与网络断开交给 commandTimeout 或重挂路径。
    if (error instanceof LivecellHttpError || error instanceof LivecellResponseFormatError) this.fail(message.event_id, error)
    return true
  }
}

function rejectedBeforeExecution(error: LivecellHttpError): boolean {
  return error.status === 429 || (error.status === 503 && error.retryAfter)
}

function delay(ms: number) {
  return new Promise<void>((resolve) => setTimeout(resolve, ms))
}
