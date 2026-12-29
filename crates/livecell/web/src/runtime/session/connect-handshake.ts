import type { KxedHooks } from '#runtime/behavior/hooks'
import type { Command, WireMessage } from '#runtime/protocol/index'
import type { TransportManager } from '#runtime/transport/manager'
import type { LivecellPageState } from './page-state'

// 握手声明本 runtime 识别接收确认帧；未启用接收确认的对端忽略 connect 的 payload。
const CONNECT_PAYLOAD = Object.freeze({ ack: true, region_patch: true })

export type Envelope = (command: Command, id?: string) => WireMessage

export interface ConnectHandshakeHost {
  hooks: KxedHooks
  transports: TransportManager
  state: LivecellPageState
  envelope: Envelope
  inFlightOverHttp(): boolean
}

// 发送 WS 握手、在同一连接上切绑新页面或重建连接，并追踪过渡期状态，避免旧页推送或被取代的 connect 响应误报错误。
export class ConnectHandshake {
  static readonly #MAX_RETRIES = 3
  readonly #host: ConnectHandshakeHost
  readonly #superseded = new Set<string>()
  #page = ''
  #revision = 0
  #retries = 0
  #deferred = false
  #switchingFrom = ''
  #eventId = ''

  constructor(host: ConnectHandshakeHost) {
    this.#host = host
  }

  // 断线时改走 POST 的在途命令会推进服务端 revision：此刻握手必然 revision_conflict，等它结算后再带最新 revision 握手，已执行的命令不被误判为需要重挂。
  #send() {
    const { hooks, transports, state, envelope } = this.#host
    if (this.#eventId) this.#superseded.add(this.#eventId)
    this.#deferred = this.#host.inFlightOverHttp()
    if (this.#deferred) {
      this.#eventId = ''
      this.#page = ''
      return
    }
    this.#page = state.page
    this.#revision = state.revision
    this.#eventId = hooks.eventId()
    transports.websocketSend(envelope({ scope: state.page, target: 'connect', payload: CONNECT_PAYLOAD, kind: 'connect', loading: null, replace: false, operation: 'none' }, this.#eventId))
  }

  // POST 切页后优先在同一条已打开的 WS 上重发 connect 切换绑定，避免 TCP/TLS 重连；无法复用时再无退避重建。
  #rebind(previousPage: string) {
    const { transports } = this.#host
    if (previousPage) this.#switchingFrom = previousPage
    const socket = transports.websocketState()
    if (socket === 'ready' || (socket === 'handshaking' && this.#eventId !== '')) {
      if (transports.websocketRebind?.()) {
        this.#retries = 0
        this.#send()
        return
      }
      this.reconnect()
    } else if (socket === 'backoff') this.reconnect()
  }

  get eventId() {
    return this.#eventId
  }

  opened() {
    const { state } = this.#host
    if (state.closed || !state.read()) return
    this.#retries = 0
    this.#send()
  }

  // 推迟的握手等在途 POST 结算后补发。
  resume() {
    if (this.#deferred && !this.#host.state.closed && !this.#host.inFlightOverHttp()) this.#send()
  }

  // connect 回 revision_conflict：分叉来自握手期间经 HTTP 结算的命令时重新握手，只有真正的分叉才重挂。
  retry() {
    const { state } = this.#host
    if (state.closed || this.#retries >= ConnectHandshake.#MAX_RETRIES) return false
    if (!this.#host.inFlightOverHttp() && state.revision === this.#revision) return false
    this.#retries += 1
    this.#send()
    return true
  }

  stale(page: string) {
    return Boolean(this.#page && page === this.#page && page !== this.#host.state.page)
  }

  isSwitchingFrom(page: string) {
    return Boolean(this.#switchingFrom && page === this.#switchingFrom)
  }

  consumeSuperseded(eventId: string) {
    return this.#superseded.delete(eventId)
  }

  syncPush(previousPage = '', commandTransport?: string) {
    const { transports, state } = this.#host
    if (state.closed || state.detached) return
    const pageChanged = previousPage !== '' && previousPage !== state.page
    const result = transports.syncPush(state.pushTransport, pageChanged)
    if (result === 'rebind_ws' && pageChanged && commandTransport !== 'websocket') this.#rebind(previousPage)
  }

  reconnect() {
    const { transports, state } = this.#host
    if (state.closed || state.detached) return
    this.reset()
    transports.stop()
    transports.start(state.pushTransport)
  }

  completed() {
    this.#eventId = ''
    this.#page = ''
    this.#switchingFrom = ''
    this.#superseded.clear()
  }

  reset() {
    this.#deferred = false
    this.completed()
  }
}
