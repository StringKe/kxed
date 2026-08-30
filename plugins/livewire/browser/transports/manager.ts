import type { KxedCapabilities, WireMessage } from '../protocol'
import { GetTransport } from './get'
import { HttpChannel, LivewireHttpError } from './http'
import { PostTransport } from './post'
import { QueryTransport } from './query'
import type { TransportFailure, TransportReceiver } from './types'
import { WebSocketTransport, type WebSocketLifecycle } from './websocket'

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
    try {
      await this.receive(await response)
    } catch (error) {
      if (error instanceof LivewireHttpError && error.status >= 400 && error.status < 500 && error.status !== 408 && error.status !== 429) this.fail(message.event_id, error)
    }
  }
}
