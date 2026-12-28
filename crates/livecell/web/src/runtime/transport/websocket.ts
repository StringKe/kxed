import type { WireMessage } from '#runtime/protocol/index'
import type { TransportReceiver } from './types'
import { MessageAssembler } from './chunks'
import { COMMAND_TIMEOUT_MS } from './command-deadline'

export type WebSocketTransportState = 'idle' | 'connecting' | 'handshaking' | 'ready' | 'backoff' | 'stopped'

export type DisconnectReason = 'handshake_failed' | 'handshake_timeout' | 'probe_timeout' | 'server_closed' | 'abnormal_close' | 'command_timeout' | 'network_resume' | 'exhausted'

export interface DisconnectDetail {
  reason: DisconnectReason
  code: number | null
  stage: WebSocketTransportState
  attempts: number
}

export interface WebSocketLifecycle {
  opened(): void
  disconnected(detail?: DisconnectDetail): void
  malformed(error: unknown): void
  exhausted(attempts: number, detail?: DisconnectDetail): void
  acknowledged?(eventId: string): void
  busy?(): boolean
}

interface CommandAck {
  $kxed: 'ack'
  id: string
}

function isCommandAck(value: unknown): value is CommandAck {
  return Boolean(value && typeof value === 'object' && (value as CommandAck).$kxed === 'ack' && typeof (value as CommandAck).id === 'string')
}

export class WebSocketTransport {
  // 上限只把连续失败的 WS 降级为 HTTP-only，绝不熄火命令泵；真正的结构性放弃由 RemountController 预算承担。
  static readonly #MAX_RECONNECT_ATTEMPTS = 8
  static readonly #BASE_BACKOFF_MS = 250
  static readonly #MAX_BACKOFF_MS = 30000
  // 黑洞网络上的建连与握手可能既不成功也不报错：超过期限按断线弃掉，进入重连退避与 HTTP-only 降级。
  static readonly #HANDSHAKE_TIMEOUT_MS = 10000
  // 网络恢复与回到可见常在大量标签页上同时发生，即时重连也要错开，避免同一时刻压向服务端。
  static readonly #RESUME_SPREAD_MS = 1000
  readonly #endpoint: () => string
  readonly #receive: TransportReceiver
  readonly #lifecycle: WebSocketLifecycle
  readonly #jitter: () => number
  readonly #assembler = new MessageAssembler()
  #socket: WebSocket | null = null
  #reconnectTimer: number | null = null
  #deadlineTimer: number | null = null
  #reconnectAttempt = 0
  #state: WebSocketTransportState = 'idle'
  // degraded 是「本部署 WS 不可用」的结论，只有握手成功才撤销；probeArmed 让降级后的首次交互再探一次。
  #degraded = false
  #probeArmed = false
  #triggersBound = false
  #lastDisconnect: DisconnectDetail | null = null

  constructor(endpoint: () => string, receive: TransportReceiver, lifecycle: WebSocketLifecycle, jitter: () => number = Math.random) {
    this.#endpoint = endpoint
    this.#receive = receive
    this.#lifecycle = lifecycle
    this.#jitter = jitter
  }

  #connect() {
    if (this.#state === 'stopped') return
    this.#state = 'connecting'
    let candidate: WebSocket
    try {
      candidate = new WebSocket(this.#url())
    } catch (error) {
      this.#lifecycle.malformed(error)
      this.#scheduleReconnect()
      return
    }
    this.#socket = candidate
    this.#armDeadline(candidate)
    candidate.addEventListener('open', () => {
      if (this.#socket !== candidate) return
      this.#clearDeadline()
      this.#state = 'handshaking'
      this.#lifecycle.opened()
    })
    candidate.addEventListener('message', (event) => {
      if (this.#socket !== candidate || typeof event.data !== 'string') return
      if (this.#state === 'ready') this.#clearDeadline()
      try {
        const frame: unknown = JSON.parse(event.data)
        if (isCommandAck(frame)) {
          this.#lifecycle.acknowledged?.(frame.id)
          return
        }
        const assembled = this.#assembler.accept(frame)
        if (!assembled.handled || assembled.value !== undefined) void Promise.resolve(this.#receive(assembled.value)).catch((error) => this.#lifecycle.malformed(error))
      } catch (error) {
        this.#lifecycle.malformed(error)
        candidate.close()
      }
    })
    candidate.addEventListener('close', (event) => {
      if (this.#socket !== candidate) return
      const stage = this.#state
      this.#socket = null
      this.#clearDeadline()
      this.#assembler.clear()
      if (stage === 'stopped') return
      const code = typeof (event as CloseEvent | undefined)?.code === 'number' ? (event as CloseEvent).code : null
      const reason: DisconnectReason = stage === 'connecting' ? 'handshake_failed' : code !== null && code !== 1006 ? 'server_closed' : 'abnormal_close'
      const detail: DisconnectDetail = { reason, code, stage, attempts: this.#reconnectAttempt }
      this.#lastDisconnect = detail
      this.#lifecycle.disconnected(detail)
      this.#scheduleReconnect()
    })
    candidate.addEventListener('error', () => candidate.close())
  }

  #scheduleReconnect() {
    if (this.#state === 'stopped' || this.#reconnectTimer !== null) return
    if (this.#reconnectAttempt >= WebSocketTransport.#MAX_RECONNECT_ATTEMPTS) {
      this.#degraded = true
      this.#probeArmed = true
      const detail: DisconnectDetail = {
        reason: 'exhausted',
        code: this.#lastDisconnect?.code ?? null,
        stage: this.#lastDisconnect?.stage ?? this.#state,
        attempts: this.#reconnectAttempt,
      }
      this.#lastDisconnect = detail
      this.#lifecycle.exhausted(this.#reconnectAttempt, detail)
      this.#reconnectAttempt = Math.floor(WebSocketTransport.#MAX_RECONNECT_ATTEMPTS / 2)
    }
    this.#state = 'backoff'
    const base = Math.min(WebSocketTransport.#MAX_BACKOFF_MS, WebSocketTransport.#BASE_BACKOFF_MS * 2 ** this.#reconnectAttempt++)
    // full jitter：节点重启后整批连接在同一刻断开，窄幅抖动会让它们按指数节拍成团重连。
    this.#reconnectAfter(Math.round(base * this.#jitter()))
  }

  #reconnectAfter(delay: number) {
    this.#reconnectTimer = window.setTimeout(() => {
      this.#reconnectTimer = null
      this.#connect()
    }, delay)
  }

  #armDeadline(socket: WebSocket) {
    this.#clearDeadline()
    this.#deadlineTimer = window.setTimeout(() => {
      this.#deadlineTimer = null
      if (this.#socket === socket && (this.#state === 'connecting' || this.#state === 'handshaking')) this.abandon('handshake_timeout')
    }, WebSocketTransport.#HANDSHAKE_TIMEOUT_MS)
  }

  #clearDeadline() {
    if (this.#deadlineTimer !== null) window.clearTimeout(this.#deadlineTimer)
    this.#deadlineTimer = null
  }

  // 已就绪的 socket 可能半开且无出站数据就等不来 close：按断线弃掉，清零退避重连。
  #resume(reason: DisconnectReason = 'network_resume') {
    if (this.#state === 'ready') this.abandon(reason)
    this.#resumeImmediate(true)
  }

  // 回到可见时发一帧只换回确认的探活帧，期限内收不到任何服务端帧按 resume 处理。
  // 服务端在命令返回前不读下一帧：在途 WS 命令期间不探活，由命令自己的期限判定半开。
  #probe() {
    const socket = this.#socket
    if (!this.ready() || this.#deadlineTimer !== null || this.#lifecycle.busy?.()) return
    try {
      socket!.send(JSON.stringify({ $kxed: 'ping', id: 'probe' }))
    } catch {
      return this.#resume()
    }
    this.#deadlineTimer = window.setTimeout(() => {
      this.#deadlineTimer = null
      if (this.#socket === socket) this.#resume('probe_timeout')
    }, COMMAND_TIMEOUT_MS)
  }

  // 三个即时重试触发点：网络恢复、回到可见、以及降级后的首次用户交互；
  // 命中时清零退避提前重连，避免可恢复的传输故障拖满整个退避周期。
  #bindRetryTriggers() {
    if (this.#triggersBound) return
    this.#triggersBound = true
    window.addEventListener('online', () => this.#resume())
    document.addEventListener('visibilitychange', () => {
      if (document.visibilityState !== 'visible') return
      this.#probe()
      this.#resumeImmediate(true)
    })
    const interaction = () => {
      if (this.#probeArmed) this.#resumeImmediate(false)
    }
    document.addEventListener('pointerdown', interaction)
    document.addEventListener('keydown', interaction)
  }

  #resumeImmediate(spread: boolean) {
    if (this.#state !== 'backoff') return
    if (this.#reconnectTimer !== null) {
      window.clearTimeout(this.#reconnectTimer)
      this.#reconnectTimer = null
    }
    this.#reconnectAttempt = 0
    this.#probeArmed = false
    if (spread) this.#reconnectAfter(Math.round(this.#jitter() * WebSocketTransport.#RESUME_SPREAD_MS))
    else this.#connect()
  }

  #url() {
    const url = new URL(this.#endpoint(), window.location.href)
    url.protocol = url.protocol === 'https:' ? 'wss:' : 'ws:'
    return url
  }

  start() {
    if (this.#state !== 'idle' && this.#state !== 'stopped') return
    // stop() 把状态置为 'stopped'，connect() 会拒绝它；重开前必须归位 'idle'，否则 commandTimeout / 重挂完成后的 transports.start() 永远连不回去。
    this.#state = 'idle'
    this.#bindRetryTriggers()
    this.#connect()
  }

  stop() {
    this.#state = 'stopped'
    if (this.#reconnectTimer !== null) window.clearTimeout(this.#reconnectTimer)
    this.#reconnectTimer = null
    this.#clearDeadline()
    this.#assembler.clear()
    const socket = this.#socket
    this.#socket = null
    if (socket && socket.readyState < WebSocket.CLOSING) socket.close()
  }

  // 半开 socket 的 close 事件可能迟迟不来：先摘下再关，立即按断线处理并进入重连退避。
  abandon(reason: DisconnectReason = 'command_timeout') {
    const socket = this.#socket
    if (!socket || this.#state === 'stopped') return
    const stage = this.#state
    this.#socket = null
    this.#clearDeadline()
    this.#assembler.clear()
    if (socket.readyState < WebSocket.CLOSING) socket.close()
    const detail: DisconnectDetail = { reason, code: null, stage, attempts: this.#reconnectAttempt }
    this.#lastDisconnect = detail
    this.#lifecycle.disconnected(detail)
    this.#scheduleReconnect()
  }

  ready() {
    return this.#state === 'ready' && Boolean(this.#socket && this.#socket.readyState === WebSocket.OPEN)
  }

  currentState() {
    return this.#state
  }

  isDegraded() {
    return this.#degraded
  }

  markReady() {
    if (this.#state !== 'handshaking' || !this.#socket || this.#socket.readyState !== WebSocket.OPEN) return false
    this.#state = 'ready'
    this.#clearDeadline()
    this.#reconnectAttempt = 0
    this.#degraded = false
    this.#probeArmed = false
    return true
  }

  // 在已打开的 socket 上切回 handshaking，直接发送新页 connect 帧而不断开 TCP/TLS。
  rebind() {
    if ((this.#state !== 'ready' && this.#state !== 'handshaking') || !this.#socket || this.#socket.readyState !== WebSocket.OPEN) return false
    this.#state = 'handshaking'
    this.#clearDeadline()
    this.#assembler.clear()
    return true
  }

  send(message: WireMessage) {
    const handshake = this.#state === 'handshaking' && message.kind === 'connect'
    // remount 只走 HTTP：需要 Set-Cookie 覆盖当前 session，WS 帧拿不到 Set-Cookie。
    if (message.kind === 'query' || message.kind === 'remount' || (!handshake && !this.ready())) return false
    // 序列化异常属于调用方数据错误，不能被下面的 catch 当成 socket 故障关掉连接。
    const frame = JSON.stringify(message)
    try {
      this.#socket!.send(frame)
      // 期限从 connect 帧真正发出算起：握手推迟到在途 HTTP 命令结算期间不计时。
      if (handshake) this.#armDeadline(this.#socket!)
      return true
    } catch {
      this.#socket?.close()
      return false
    }
  }
}
