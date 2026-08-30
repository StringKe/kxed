import type { WireMessage } from '../protocol'
import type { TransportReceiver } from './types'
import { MessageAssembler } from './chunks'

export type WebSocketTransportState = 'idle' | 'connecting' | 'handshaking' | 'ready' | 'backoff' | 'stopped'

export interface WebSocketLifecycle {
  opened(): void
  disconnected(): void
  malformed(error: unknown): void
}

export class WebSocketTransport {
  private readonly assembler = new MessageAssembler()
  private socket: WebSocket | null = null
  private reconnectTimer: number | null = null
  private reconnectAttempt = 0
  private state: WebSocketTransportState = 'idle'

  constructor(
    private readonly endpoint: () => string,
    private readonly receive: TransportReceiver,
    private readonly lifecycle: WebSocketLifecycle,
  ) {}

  start() {
    if (this.state !== 'idle' && this.state !== 'stopped') return
    this.connect()
  }

  stop() {
    this.state = 'stopped'
    if (this.reconnectTimer !== null) window.clearTimeout(this.reconnectTimer)
    this.reconnectTimer = null
    this.assembler.clear()
    const socket = this.socket
    this.socket = null
    if (socket && socket.readyState < WebSocket.CLOSING) socket.close()
  }

  ready() {
    return this.state === 'ready' && Boolean(this.socket && this.socket.readyState === WebSocket.OPEN)
  }

  currentState() {
    return this.state
  }

  markReady() {
    if (this.state !== 'handshaking' || !this.socket || this.socket.readyState !== WebSocket.OPEN) return false
    this.state = 'ready'
    this.reconnectAttempt = 0
    return true
  }

  send(message: WireMessage) {
    const handshake = this.state === 'handshaking' && message.kind === 'connect'
    if (message.kind === 'query' || (!handshake && !this.ready())) return false
    try {
      this.socket!.send(JSON.stringify(message))
      return true
    } catch {
      this.socket?.close()
      return false
    }
  }

  private connect() {
    if (this.state === 'stopped') return
    this.state = 'connecting'
    let candidate: WebSocket
    try {
      candidate = new WebSocket(this.url())
    } catch (error) {
      this.lifecycle.malformed(error)
      this.scheduleReconnect()
      return
    }
    this.socket = candidate
    candidate.addEventListener('open', () => {
      if (this.socket !== candidate) return
      this.state = 'handshaking'
      this.lifecycle.opened()
    })
    candidate.addEventListener('message', (event) => {
      if (this.socket !== candidate || typeof event.data !== 'string') return
      try {
        const assembled = this.assembler.accept(JSON.parse(event.data))
        if (!assembled.handled || assembled.value !== undefined) void Promise.resolve(this.receive(assembled.value)).catch((error) => this.lifecycle.malformed(error))
      } catch (error) {
        this.lifecycle.malformed(error)
        candidate.close()
      }
    })
    candidate.addEventListener('close', () => {
      if (this.socket !== candidate) return
      this.socket = null
      this.assembler.clear()
      if (this.state === 'stopped') return
      this.lifecycle.disconnected()
      this.scheduleReconnect()
    })
    candidate.addEventListener('error', () => candidate.close())
  }

  private scheduleReconnect() {
    if (this.state === 'stopped' || this.reconnectTimer !== null) return
    this.state = 'backoff'
    const delay = Math.min(30000, 250 * 2 ** this.reconnectAttempt++)
    this.reconnectTimer = window.setTimeout(() => {
      this.reconnectTimer = null
      this.connect()
    }, delay)
  }

  private url() {
    const url = new URL(this.endpoint(), window.location.href)
    url.protocol = url.protocol === 'https:' ? 'wss:' : 'ws:'
    return url
  }
}
