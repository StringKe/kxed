import type { KxedCapabilities, WireMessage } from '../protocol'
import { GetTransport } from './get'
import { HttpChannel, LivewireHttpError } from './http'
import { PostTransport } from './post'
import { QueryTransport } from './query'
import type { TransportFailure, TransportReceiver } from './types'
import { WebSocketTransport, type WebSocketLifecycle } from './websocket'

// 5xx/408/429 的有界抖动重试：转发失败（503 + Retry-After）在 N>1 下是常态，
// 静默吞掉会把每一次失败都拖到 commandTimeout 才暴露。
const MAX_POST_RETRIES = 2
const RETRY_DELAYS_MS = [250, 750]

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
    if (error instanceof LivewireHttpError && isRetryablePostFailure(error.status) && attempt < MAX_POST_RETRIES) {
      await delay(Math.round(RETRY_DELAYS_MS[attempt] * (0.75 + this.jitter() / 2)))
      return false
    }
    // 4xx（除 408/429）与重试耗尽的 5xx 必须显式失败；非 HTTP 错误（abort/网络断开）
    // 保持既有语义，交给 commandTimeout 或重挂路径处理。
    if (error instanceof LivewireHttpError && isPermanentPostFailure(error.status)) this.fail(message.event_id, error)
    return true
  }
}

function isRetryablePostFailure(status: number): boolean {
  return status >= 500 || status === 408 || status === 429
}

function isPermanentPostFailure(status: number): boolean {
  return status >= 400 && status < 500 && status !== 408 && status !== 429
}

function delay(ms: number) {
  return new Promise<void>((resolve) => setTimeout(resolve, ms))
}
