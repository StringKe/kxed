import type { KxedCapabilities, WireMessage } from '../protocol'
import { GetTransport } from './get'
import { HttpChannel, LivecellHttpError, LivecellResponseFormatError } from './http'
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
    if (error instanceof LivecellHttpError && isRetryablePostFailure(error.status) && attempt < MAX_POST_RETRIES) {
      await delay(Math.round(RETRY_DELAYS_MS[attempt] * (0.75 + this.jitter() / 2)))
      return false
    }
    // 走到这里说明重试已经用尽或失败是确定性的：HTTP 状态错误与 2xx 非 JSON 都必须显式失败，
    // 静默返回会一路挂到 8s commandTimeout 再进 'fatal'。abort 与网络断开交给 commandTimeout 或重挂路径。
    if (error instanceof LivecellHttpError || error instanceof LivecellResponseFormatError) this.fail(message.event_id, error)
    return true
  }
}

function isRetryablePostFailure(status: number): boolean {
  return status >= 500 || status === 408 || status === 429
}

function delay(ms: number) {
  return new Promise<void>((resolve) => setTimeout(resolve, ms))
}
