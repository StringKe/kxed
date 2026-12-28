import { BusyState } from './busy-state'
import { KxedHooks } from '#runtime/behavior/hooks'
import type { ActiveCommand, Command, KxedResult, WireMessage, WireResponse } from '#runtime/protocol/index'
import { rejectionRetryDelay, type TransportManager } from '#runtime/transport/index'
import type { DisconnectDetail } from '#runtime/transport/websocket'
import { claimPostReplay, CommandDeadline, COMMAND_TIMEOUT_MS, LivecellTimeoutError } from '#runtime/transport/command-deadline'
import { CommandQueue } from './command-queue'
import { ConnectTracker } from './connect-tracker'
import { captureCommandDirtySnapshots, confirmDelivered, transferCommandDirtySnapshots } from './dirty-snapshots'
import { LivecellDisconnectedError, LivecellRemountError, reportError, serializationError } from '#runtime/protocol/errors'
import { LivecellPageState } from './page-state'

// 握手声明本 runtime 识别接收确认帧；未启用接收确认的对端忽略 connect 的 payload。
const CONNECT_PAYLOAD = Object.freeze({ ack: true, region_patch: true })

type Envelope = (command: Command, id?: string) => WireMessage

// 承载命令队列的发送、超时重放与连接握手推进，不解读响应内容（响应解码与 effect 派发属于 ResponseApply）。
// paused 三态：false 正常；'remount' 只放行 kind === 'remount' 的命令；'fatal' 冻结整条队列，由 WS 重连握手（completeHandshake）或 WS 退避耗尽后的 HTTP-only 降级（resumeDegraded）解除。
export class CommandPump {
  private readonly commands = new CommandQueue()
  private readonly busy = new BusyState()
  private readonly deadline = new CommandDeadline(() => this.transports.capabilities())
  private paused: false | 'remount' | 'fatal' = false
  private readonly connect = new ConnectTracker()

  get connectEventId() {
    return this.connect.eventId
  }

  constructor(
    private readonly hooks: KxedHooks,
    private readonly transports: TransportManager,
    private readonly state: LivecellPageState,
    private readonly envelope: Envelope,
    private readonly onFailed: (command: Command, error: unknown) => void = () => {},
    private readonly attach: () => Promise<boolean> = () => Promise.resolve(false),
  ) {}

  enqueue(command: Command): Promise<KxedResult> {
    // 关闭后的泵不会再发送：排进队列只会让调用方永远等不到结果。
    if (this.state.closed) return Promise.reject(new Error('Livecell page closed'))
    if (this.state.detached && command.kind !== 'remount') return this.afterAttach(command)
    captureCommandDirtySnapshots(command, typeof this.state.root === 'function' ? this.state.root() : null)
    return new Promise((resolve, reject) => {
      this.hooks.emit('message.enqueued', { kind: command.kind, target: command.target, scope: command.scope })
      this.commands.enqueue(command, { resolve, reject }, (target, loading) => this.busy.set(target, loading))
      this.pump()
    })
  }

  // 可缓存首屏在读者第一次交互时才有服务端 page：先挂载，再用新 page 重新排队这条命令。
  private async afterAttach(command: Command): Promise<KxedResult> {
    const detached = this.state.page
    if (!(await this.attach())) throw new Error('Livecell page could not be mounted')
    return this.enqueue(command.scope === detached ? { ...command, scope: this.state.page } : command)
  }

  pump() {
    for (;;) {
      if (this.state.closed || this.paused === 'fatal' || this.commands.active() || this.commands.empty() || !this.state.read()) return
      const command = this.commands.next(this.state.page, (stale) => this.rejectCommand(stale, new Error('Livecell page changed')))
      if (!command) return
      if (this.paused === 'remount' && command.kind !== 'remount') {
        // rejectCommand 不走失败提示：这条命令从未发出，用户需要知道操作没有生效。
        const error = new LivecellRemountError(false)
        this.rejectCommand(command, error)
        this.onFailed(command, error)
        continue
      }
      const outgoing = this.envelope(command, command.resendEventId)
      // 序列化失败是调用方的数据错误：交给 transport 会被当成断线处理，关掉健康的 WS 并拖到超时进 'fatal'。
      const invalid = serializationError(outgoing)
      if (invalid) {
        this.rejectCommand(command, invalid)
        reportError(invalid)
        continue
      }
      const timer = window.setTimeout(() => this.commandTimeout(outgoing.event_id), COMMAND_TIMEOUT_MS)
      const socketReady = this.transports.websocketReady()
      if (command.preferredTransport === 'websocket' && !socketReady) {
        window.clearTimeout(timer)
        this.busy.set(command.loading, false)
        ;(command.waiters || []).forEach((waiter) => waiter.reject(new Error('Livecell WebSocket is unavailable')))
        continue
      }
      const preferWs = command.preferredTransport === 'websocket' || (command.preferredTransport !== 'post' && this.state.commandTransport === 'websocket')
      const transport = command.preferredTransport === 'query' ? 'query' : preferWs && socketReady ? 'websocket' : 'http'
      const active: ActiveCommand = { ...command, eventId: outgoing.event_id, outgoing, timer, replayCount: 0, transport, sentAt: this.deadline.started(), busyRetries: 0 }
      transferCommandDirtySnapshots(command, active)
      this.deadline.prepare()
      this.commands.activate(active)
      this.hooks.emit('message.sent', outgoing)
      if (active.transport === 'websocket') this.transports.websocketSend(outgoing)
      else if (active.transport === 'query') void this.transports.query(outgoing)
      else void this.transports.post(outgoing)
      return
    }
  }

  private commandTimeout(id: string) {
    const active = this.commands.active()
    if (active?.eventId !== id) return
    const remaining = this.deadline.remaining(active)
    // 8s 内连接收确认都没有，或确认后过了服务端预算仍无回执：socket 已半开，close 事件不会来。
    // 改用同一 event_id 走 POST，服务端按 event_id 去重；同时弃掉半开 socket 按断线重连。
    if (active.transport === 'websocket' && active.preferredTransport !== 'websocket') {
      this.hooks.emit('message.retrying', active.outgoing)
      // 先改 transport：弃掉 socket 会同步走 transportDisconnected，不能让它再发一次 POST。
      active.transport = 'http'
      this.transports.websocketAbandon()
      this.postInstead(active)
      return
    }
    if (claimPostReplay(active)) {
      this.rearm(active, Math.max(COMMAND_TIMEOUT_MS, remaining ?? 0))
      this.hooks.emit('message.retrying', active.outgoing)
      void this.transports.replayPost(active.outgoing)
      return
    }
    // QUERY 不能重放、重放过的 POST 不再重发：等满服务端预算，服务端仍在执行时不判超时。
    if (active.transport !== 'websocket' && remaining !== null && remaining > 0) {
      this.rearm(active, remaining)
      return
    }
    this.paused = 'fatal'
    const error = new LivecellTimeoutError()
    if (active.transport === 'http') this.transports.cancelPost(id)
    this.failActive(id, error, false)
    this.commands.drain((queued) => this.rejectCommand(queued, error))
    this.restartTransports()
  }

  // 改走 POST 的命令重新计一整段期限：沿用 WS 段的剩余时间会让 POST 首段刚发出就被重放中止。
  private postInstead(active: ActiveCommand) {
    active.transport = 'http'
    this.rearm(active, COMMAND_TIMEOUT_MS)
    void this.transports.post(active.outgoing)
  }

  private rearm(active: ActiveCommand, ms: number) {
    window.clearTimeout(active.timer)
    active.timer = window.setTimeout(() => this.commandTimeout(active.eventId), ms)
  }

  // 'fatal' 后必须重启 transport：stop() 把 WS 置为 'stopped'，不补 start() 页面与连接一起永久冻结。
  // WS 已判定不可用时重启只是再探一次，队列立即走 HTTP-only，不等注定失败的握手或下一轮退避耗尽。
  private restartTransports() {
    this.transports.stop()
    this.transports.start(this.state.pushTransport)
    if (this.transports.websocketDegraded() || (this.state.pushTransport && this.state.pushTransport !== 'websocket')) this.resumeDegraded()
  }

  failActive(id: string, error: unknown, continueQueue = true) {
    const entry = this.commands.finish(id)
    if (!entry) return
    window.clearTimeout(entry.timer)
    this.busy.set(entry.loading, false)
    ;(entry.waiters || []).forEach((waiter) => waiter.reject(error))
    reportError(error)
    this.hooks.emit('message.failed', { eventId: id, target: entry.target, error })
    this.onFailed(entry, error)
    this.resumeConnect()
    if (continueQueue) this.pump()
  }

  // 服务端已收到 WS 命令，socket 不是半开：改等服务端预算，慢命令不再断线改走 POST。
  acknowledged(id: string) {
    const active = this.commands.active()
    if (active?.eventId !== id || active.transport !== 'websocket' || active.acked || active.received) return
    active.acked = true
    this.rearm(active, Math.max(COMMAND_TIMEOUT_MS, this.deadline.remaining(active) ?? 0))
  }

  commandInFlight() {
    const active = this.commands.active()
    return Boolean(active && !active.received)
  }

  // busy 回执表示命令在执行前被拒、连接仍可用：按 POST 遇 503 的退避节拍在原连接上重发同一 event_id。
  // 重试用尽，或剩余命令预算容不下退避加服务端再等一轮页锁时返回 false，由调用方按命令错误结算，不等计时器到期弃掉连接。
  // 命令已以同一 event_id 改走 POST 时这条回执作废，结果由 POST 结算。
  retryBusy(id: string | undefined) {
    const active = this.commands.active()
    if (active?.eventId !== id) return false
    if (!active) throw new TypeError("Cannot read properties of null (reading 'transport')")
    if (active.transport !== 'websocket') return true
    const wait = rejectionRetryDelay(active.busyRetries++, 0, Math.random)
    const left = this.deadline.remaining(active, 1)
    if (!wait || (left !== null && left < wait)) return false
    window.setTimeout(() => {
      if (this.commands.active() !== active || active.transport !== 'websocket') return
      this.hooks.emit('message.retrying', active.outgoing)
      this.transports.websocketSend(active.outgoing)
    }, wait)
    return true
  }

  // deadline 覆盖传输往返与资产下载，之后等 morph 帧的时间不计入：隐藏标签页暂停 rAF 时不能把服务端已执行的命令判为超时、重放或因断线改走 POST。
  received(id: string) {
    const entry = this.commands.pending(id)
    if (!entry) return
    window.clearTimeout(entry.timer)
    entry.received = true
  }

  complete(id: string, response: WireResponse) {
    const entry = this.commands.finish(id)
    if (!entry) return
    window.clearTimeout(entry.timer)
    const valid = !response.effects.some((effect) => effect.kind === 'validation')
    const followed = valid && this.commands.follow(entry)
    this.busy.set(entry.loading, followed)
    // 同一次动作还有后一条：等待方与 message.completed 都留给最后一条。前置消息带校验错误时动作不再发出，等待方不能当作成功。
    if (!followed) {
      const result = { value: response.returns[0] ?? null, returns: response.returns, revision: response.revision }
      if (entry.next) confirmDelivered(entry)
      ;(entry.waiters || []).forEach((waiter) => (entry.next ? waiter.reject(new Error('Livecell action stopped by validation errors')) : waiter.resolve(result)))
      this.hooks.emit('message.completed', { eventId: id, target: entry.target, result, valid, modalPath: entry.modalPath })
    }
    this.resumeConnect()
    this.pump()
  }

  transportOpened() {
    if (this.state.closed || !this.state.read()) return
    this.connect.resetRetries()
    this.sendConnect()
  }

  // 断线时改走 POST 的在途命令会推进服务端 revision：此刻握手必然 revision_conflict，等它结算后再带最新 revision 握手，已执行的命令不被误判为需要重挂。
  private sendConnect() {
    if (this.inFlightOverHttp()) {
      this.connect.beginDeferred()
      return
    }
    const eventId = this.hooks.eventId()
    this.connect.begin(this.state.page, this.state.revision, eventId)
    this.transports.websocketSend(this.envelope({ scope: this.state.page, target: 'connect', payload: CONNECT_PAYLOAD, kind: 'connect', loading: null, replace: false, operation: 'none' }, eventId))
  }

  // connect 回 revision_conflict：分叉来自握手期间经 HTTP 结算的命令时重新握手，只有真正的分叉才重挂。
  retryConnect() {
    if (this.state.closed || !this.connect.canRetry(this.inFlightOverHttp(), this.state.revision)) return false
    this.sendConnect()
    return true
  }

  inFlightOverHttp() {
    const active = this.commands.active()
    return Boolean(active && active.transport !== 'websocket' && active.kind !== 'query')
  }

  staleConnect = (page: string) => this.connect.stale(page, this.state.page)
  isSwitchingFrom = (page: string) => this.connect.isSwitchingFrom(page)
  isSupersededConnect = (eventId: string) => this.connect.consumeSuperseded(eventId)

  // POST 切页后优先在同一条已打开的 WS 上重发 connect 切换绑定，避免 TCP/TLS 重连；无法复用时再无退避重建。
  syncSocketPage(previousPage = '') {
    this.connect.markSwitchingFrom(previousPage)
    const state = this.transports.websocketState()
    if (state === 'ready' || (state === 'handshaking' && this.connect.eventId !== '')) {
      if (this.transports.websocketRebind?.()) {
        this.connect.resetRetries()
        this.sendConnect()
        return
      }
      this.reconnectForCurrentPage()
    } else if (state === 'backoff') this.reconnectForCurrentPage()
  }

  syncPushTransport(previousPage = '', commandTransport?: string) {
    if (this.state.closed || this.state.detached) return
    const pageChanged = previousPage !== '' && previousPage !== this.state.page
    const result = this.transports.syncPush(this.state.pushTransport, pageChanged)
    if (result === 'rebind_ws' && pageChanged && commandTransport !== 'websocket') this.syncSocketPage(previousPage)
  }

  reconnectForCurrentPage() {
    if (this.state.closed || this.state.detached) return
    this.connect.resetAll()
    this.transports.stop()
    this.transports.start(this.state.pushTransport)
  }

  private resumeConnect() {
    if (this.connect.isDeferred() && !this.state.closed && !this.inFlightOverHttp()) this.sendConnect()
  }

  transportDisconnected(detail?: DisconnectDetail) {
    if (this.state.closed) return
    this.connect.resetAll()
    const active = this.commands.active()
    if (active?.transport === 'websocket' && !active.received) {
      if (active.preferredTransport === 'websocket') this.failActive(active.eventId, new LivecellDisconnectedError())
      else this.postInstead(active)
    }
    window.dispatchEvent(new CustomEvent('livecell:disconnected', detail ? { detail } : undefined))
  }

  completeHandshake() {
    if (!this.transports.websocketMarkReady()) return reportError(new Error('Livecell WebSocket handshake completed in an invalid state'))
    this.paused = false
    this.connect.clearActive()
    window.dispatchEvent(new CustomEvent('livecell:connected'))
    this.pump()
  }

  pending = (eventId: string) => this.commands.pending(eventId)
  activeEventId = () => this.commands.active()?.eventId || ''
  finished = (eventId: string) => this.commands.finished(eventId)
  has = (eventId: string) => this.commands.has(eventId)

  abortForRecovery(command: ActiveCommand, error: Error) {
    this.paused = 'fatal'
    this.failActive(command.eventId, error, false)
    this.commands.drain((queued) => this.rejectCommand(queued, error))
    this.restartTransports()
  }

  // WS 在该部署里根本连不上（企业代理/CDN 屏蔽 Upgrade）时的 'fatal' 出口：退避耗尽即降级为 HTTP-only 继续发命令，绝不让一次超时永久冻结页面。
  resumeDegraded() {
    if (this.state.closed || this.paused !== 'fatal') return
    this.paused = false
    this.pump()
  }

  // 重挂入口把泵切到 'remount' 态：只有 remount 命令可以发出，其余排队命令被就地拒绝。
  pauseForRemount() {
    this.paused = 'remount'
  }

  // 重挂成功或失败后解除 'remount' 态并重启 transport：当前 WS 绑定重挂前的 page token，必须重连才能用新 token 完成握手。
  resumeFromRemount(restartTransport = true) {
    if (this.paused !== 'remount') return
    this.paused = false
    this.transports.stop()
    // 挂载失败时仍是占位 page：连接它只会换来一条重挂信号，等下一次挂载成功再连。
    if (restartTransport && !this.state.detached) this.transports.start(this.state.pushTransport)
    this.pump()
  }

  transitionCommands = (from: string, to: string) => this.commands.transition(from, to, (command) => this.rejectCommand(command, new Error('Livecell page changed')))
  drain = (error: Error) => this.commands.drain((command) => this.rejectCommand(command, error))

  rejectCommand(command: Command, error: Error) {
    if ('timer' in command && typeof command.timer === 'number') window.clearTimeout(command.timer)
    this.busy.set(command.loading, false)
    ;(command.waiters || []).forEach((waiter) => waiter.reject(error))
  }
}
