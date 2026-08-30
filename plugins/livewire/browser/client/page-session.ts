import { KxedClient, type KxedClientHost } from './kxed-client'
import { assetRegistry } from '../assets'
import { BusyState } from '../dom'
import { KxedInteractions, type KxedInteractionHost } from '../dom/interactions'
import { KxedEffects, KxedHooks } from '../extensions'
import { createWireMessage, decodeWireResponse, wireResponseEventId, type ActiveCommand, type Command, type DispatchRequest, type KxedBrowser, type KxedCapabilities, type KxedDispose, type KxedResult, type WireMessage, type WireResponse } from '../protocol'
import { TransportManager } from '../transports'
import { claimPostReplay, COMMAND_TIMEOUT_MS } from './command-deadline'
import { CommandQueue } from './command-queue'
import { KxedCommandError } from './errors'
import { LivewirePageState } from './page-state'
import { dispatchServerEvents, recoverNavigationLocation } from './response'

const EMPTY = Object.freeze({})

export class PageSession implements KxedClientHost, KxedInteractionHost {
  private readonly commands = new CommandQueue()
  private readonly busy = new BusyState()
  private readonly interactions: KxedInteractions
  private readonly transports: TransportManager
  private readonly effects: KxedEffects
  private readonly state = new LivewirePageState()
  private connectEventId = ''
  private alpineReady = false
  private paused = false
  private closed = false
  private responses = Promise.resolve()
  readonly api: KxedBrowser

  constructor(private readonly hooks: KxedHooks) {
    this.interactions = new KxedInteractions(this)
    this.effects = new KxedEffects(hooks)
    this.transports = new TransportManager(
      () => this.state.endpoint,
      (response) => this.receive(response),
      (eventId, error) => this.failActive(eventId, error),
      {
        opened: () => this.transportOpened(),
        disconnected: () => this.transportDisconnected(),
        malformed: (error) => window.dispatchEvent(new CustomEvent('livewire:error', { detail: error })),
      },
    )
    this.api = Object.freeze(new KxedClient(this, hooks))
  }

  start() {
    this.interactions.start()
    document.addEventListener('alpine:init', () => this.initializeAlpine())
    window.addEventListener('popstate', () => {
      void this.navigate(window.location.pathname + window.location.search).catch((error) => {
        window.dispatchEvent(new CustomEvent('livewire:error', { detail: error }))
        window.location.assign(window.location.href)
      })
    })
    window.addEventListener('beforeunload', () => this.drop())
    window.$kxed = this.api
    this.initializeAlpine()
    this.state.read()
    this.transports.start()
  }

  private envelope(command: Command, id = this.hooks.eventId()): WireMessage {
    return createWireMessage(command, this.state, id, EMPTY)
  }

  private enqueue(command: Command): Promise<KxedResult> {
    return new Promise((resolve, reject) => {
      this.hooks.emit('message.enqueued', { kind: command.kind, target: command.target, scope: command.scope })
      this.commands.enqueue(command, { resolve, reject }, (target, loading) => this.busy.set(target, loading))
      this.pump()
    })
  }

  private pump() {
    if (this.closed || this.paused || this.commands.active() || this.commands.empty() || !this.state.read()) return
    const command = this.commands.next(this.state.page, (stale) => this.rejectCommand(stale, new Error('Livewire page changed')))
    if (!command) return
    const outgoing = this.envelope(command)
    const timer = window.setTimeout(() => this.commandTimeout(outgoing.event_id), COMMAND_TIMEOUT_MS)
    const socketReady = this.transports.websocketReady()
    if (command.preferredTransport === 'websocket' && !socketReady) {
      window.clearTimeout(timer)
      this.busy.set(command.loading, false)
      ;(command.waiters || []).forEach((waiter) => waiter.reject(new Error('Livewire WebSocket is unavailable')))
      this.pump()
      return
    }
    const transport = command.preferredTransport === 'query' ? 'query' : command.preferredTransport === 'post' || !socketReady ? 'http' : 'websocket'
    const active: ActiveCommand = { ...command, eventId: outgoing.event_id, outgoing, timer, replayCount: 0, transport }
    this.commands.activate(active)
    this.hooks.emit('message.sent', outgoing)
    if (active.transport === 'websocket') this.transports.websocketSend(outgoing)
    else if (active.transport === 'query') void this.transports.query(outgoing)
    else void this.transports.post(outgoing)
  }

  private commandTimeout(id: string) {
    const active = this.commands.active()
    if (active?.eventId !== id) return
    if (claimPostReplay(active)) {
      active.timer = window.setTimeout(() => this.commandTimeout(id), COMMAND_TIMEOUT_MS)
      this.hooks.emit('message.retrying', active.outgoing)
      void this.transports.replayPost(active.outgoing)
      return
    }
    this.paused = true
    const error = new Error('Livewire command timed out')
    if (active.transport === 'http') this.transports.cancelPost(id)
    this.failActive(id, error, false)
    this.commands.drain((queued) => this.rejectCommand(queued, error))
    this.transports.stop()
    if (active.transport !== 'http') this.transports.start()
  }

  private failActive(id: string, error: unknown, continueQueue = true) {
    const entry = this.commands.finish(id)
    if (!entry) return
    window.clearTimeout(entry.timer)
    this.busy.set(entry.loading, false)
    ;(entry.waiters || []).forEach((waiter) => waiter.reject(error))
    window.dispatchEvent(new CustomEvent('livewire:error', { detail: error }))
    this.hooks.emit('message.failed', { eventId: id, target: entry.target, error })
    if (continueQueue) this.pump()
  }

  private complete(id: string, response: WireResponse) {
    const entry = this.commands.finish(id)
    if (!entry) return
    window.clearTimeout(entry.timer)
    this.busy.set(entry.loading, false)
    const returns = response.returns
    const result = { value: returns.length ? returns[0] : null, returns, revision: response.revision }
    ;(entry.waiters || []).forEach((waiter) => waiter.resolve(result))
    this.hooks.emit('message.completed', { eventId: id, target: entry.target, result })
    this.pump()
  }

  private transportOpened() {
    if (this.closed || !this.state.read()) return
    this.connectEventId = this.hooks.eventId()
    this.transports.websocketSend(this.envelope({ scope: this.state.page, target: 'connect', payload: EMPTY, kind: 'connect', loading: null, replace: false, operation: 'none' }, this.connectEventId))
  }

  private transportDisconnected() {
    if (this.closed) return
    const active = this.commands.active()
    if (active?.transport === 'websocket') {
      if (active.preferredTransport === 'websocket') {
        this.failActive(active.eventId, new Error('Livewire WebSocket disconnected'))
      } else {
        active.transport = 'http'
        void this.transports.post(active.outgoing)
      }
    }
    window.dispatchEvent(new CustomEvent('livewire:disconnected'))
  }

  private receive(response: unknown) {
    this.responses = this.responses
      .then(() => this.apply(response))
      .catch((error) => {
        window.dispatchEvent(new CustomEvent('livewire:error', { detail: error }))
      })
    return this.responses
  }

  private async apply(value: unknown) {
    let response: WireResponse
    try {
      response = decodeWireResponse(value)
    } catch (error) {
      this.rejectResponse(value, error instanceof Error ? error : new Error('Invalid Livewire response'))
      return
    }
    const command = typeof response.event_id === 'string' ? this.commands.pending(response.event_id) : undefined
    const connecting = response.event_id === this.connectEventId
    if (!response.event_id && response.page !== this.state.page) {
      this.report(new Error('Livewire push belongs to a different page'))
      return
    }
    if (connecting && response.page !== this.state.page) {
      this.rejectResponse(response, new Error('Livewire connect response changed page'))
      return
    }
    if (response.event_id && !connecting && !command) {
      if (this.commands.finished(response.event_id)) return
      this.report(new Error('Unexpected Livewire response event'))
      return
    }
    if (response.page !== this.state.page && command?.kind !== 'navigate') {
      this.rejectResponse(response, new Error('Livewire response changed page outside navigation'))
      return
    }
    if (response.page !== this.state.page && (!response.connection || !response.csrf)) return this.rejectResponse(response, new Error('Livewire navigation response omitted page credentials'))
    if (connecting && response.revision < this.state.revision) {
      this.hooks.emit('message.received', response)
      this.completeHandshake()
      return
    }
    if (response.page === this.state.page && response.revision < this.state.revision) {
      if (command) this.failActive(command.eventId, new Error('Stale Livewire response'))
      return
    }
    try {
      await assetRegistry.install(response.assets, this.state.endpoint)
    } catch (error) {
      const failure = error instanceof Error ? error : new Error('Livewire asset installation failed')
      if (command?.kind === 'navigate') this.recoverCommand(response, command, failure)
      else this.rejectResponse(response, failure)
      return
    }
    let element = this.state.root()
    if (!element) return this.rejectResponse(response, new Error('Missing Livewire page root'))
    const previousPage = this.state.page
    if (response.page !== previousPage) this.transitionPage(previousPage, response.page)
    this.state.page = response.page
    this.state.revision = response.revision
    element.dataset.livewirePage = this.state.page
    element.dataset.livewireRevision = String(this.state.revision)
    if (response.connection) {
      this.state.connection = response.connection
      element.dataset.livewireConnection = this.state.connection
    }
    if (response.csrf) {
      this.state.csrf = response.csrf
      element.dataset.livewireCsrf = this.state.csrf
    }
    if (previousPage !== this.state.page) this.hooks.emit('page.changed', { from: previousPage, to: this.state.page })
    const effects = command?.superseded ? response.effects.filter((effect: any) => effect.kind !== 'morph' && effect.kind !== 'validation') : response.effects
    try {
      await this.effects.applyAll(effects)
      element = this.state.root()
      if (!element) throw new Error('Missing Livewire page root after morph')
      dispatchServerEvents(response.dispatches, element)
    } catch (error) {
      const failure = error instanceof Error ? error : new Error('Livewire morph failed')
      if (command) this.recoverCommand(response, command, failure)
      else this.report(failure)
      return
    }
    this.hooks.emit('message.received', response)
    if (response.event_id === this.connectEventId) {
      this.completeHandshake()
    } else if (response.event_id && response.error) {
      this.failActive(response.event_id, new KxedCommandError(response.error, response.returns, response.revision))
    } else if (response.event_id) this.complete(response.event_id, response)
  }

  private completeHandshake() {
    if (!this.transports.websocketMarkReady()) {
      this.report(new Error('Livewire WebSocket handshake completed in an invalid state'))
      return
    }
    this.paused = false
    this.connectEventId = ''
    window.dispatchEvent(new CustomEvent('livewire:connected'))
    this.pump()
  }

  private rejectResponse(response: unknown, error: Error) {
    const eventId = wireResponseEventId(response)
    if (eventId && this.commands.has(eventId)) this.failActive(eventId, error)
    else this.report(error)
  }

  private recoverCommand(response: WireResponse, command: ActiveCommand, error: Error) {
    this.paused = true
    this.failActive(command.eventId, error, false)
    this.commands.drain((queued) => this.rejectCommand(queued, error))
    this.transports.stop()
    if (command.kind !== 'navigate') return
    try {
      recoverNavigationLocation(response.effects)
    } catch (recoveryError) {
      this.report(recoveryError)
    }
  }

  private report(error: unknown) {
    window.dispatchEvent(new CustomEvent('livewire:error', { detail: error }))
  }

  private transitionPage(from: string, to: string) {
    this.effects.clear()
    this.interactions.clear()
    this.commands.transition(from, to, (command) => this.rejectCommand(command, new Error('Livewire page changed')))
  }

  private rejectCommand(command: Command, error: Error) {
    if ('timer' in command && typeof command.timer === 'number') window.clearTimeout(command.timer)
    this.busy.set(command.loading, false)
    ;(command.waiters || []).forEach((waiter) => waiter.reject(error))
  }

  currentPage = () => this.state.page

  send(target: string, payload = EMPTY) {
    return this.dispatch({ kind: 'event', transport: 'auto', updates: [], calls: [{ method: target, params: payload === EMPTY ? [] : [payload], metadata: {} }] })
  }

  async capabilities(): Promise<KxedCapabilities> {
    if (!this.state.read()) throw new Error('Missing Livewire page root')
    return this.transports.capabilities()
  }

  dispatch(request: DispatchRequest) {
    const target = request.calls[0]?.method || request.updates[0]?.path || '$batch'
    const replace = request.updates.length === 1 && request.calls.length === 0
    return this.enqueue({ scope: this.state.page, target, payload: EMPTY, kind: request.kind, loading: this.state.root(), replace, operation: 'batch', dispatch: request, preferredTransport: request.transport })
  }

  effect(kind: string, handler: (effect: Record<string, unknown>) => void): KxedDispose {
    return this.effects.register(kind, handler)
  }

  call(target: string, loading: HTMLElement, params: unknown[] = [], metadata: Record<string, unknown> = {}, updates: { path: string; value: unknown }[] = []) {
    return this.enqueue({ scope: this.state.page, target, payload: EMPTY, kind: 'event', loading, replace: false, operation: 'batch', dispatch: { kind: 'event', transport: 'auto', updates: updates.map((update) => ({ path: update.path, value: update.value })), calls: [{ method: target, params, metadata }] } })
  }

  update(scope: string, target: string, value: unknown, loading: HTMLElement) {
    return this.enqueue({ scope, target, payload: EMPTY, kind: 'event', loading, replace: true, operation: 'batch', dispatch: { kind: 'event', transport: 'auto', updates: [{ path: target, value }], calls: [] } })
  }

  navigate(url: string) {
    return this.enqueue({ scope: this.state.page, target: url, payload: EMPTY, kind: 'navigate', loading: this.state.root(), replace: true, operation: 'none' })
  }

  private initializeAlpine() {
    if (this.alpineReady || !window.Alpine) return
    window.Alpine.magic('kxed', () => this.api)
    this.alpineReady = true
    this.effects.ready()
  }

  private drop() {
    this.closed = true
    this.effects.clear()
    this.interactions.clear()
    this.commands.drain((command) => this.rejectCommand(command, new Error('Livewire page closed')))
    if (this.state.read()) {
      const outgoing = this.envelope({ scope: this.state.page, target: 'drop', payload: EMPTY, kind: 'drop', loading: null, replace: false, operation: 'none' })
      navigator.sendBeacon(this.state.endpoint, new Blob([JSON.stringify(outgoing)], { type: 'application/json' }))
    }
    this.transports.stop()
    this.hooks.emit('runtime.destroyed', { page: this.state.page })
    this.hooks.destroy()
  }
}
