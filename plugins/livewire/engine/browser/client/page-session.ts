import { KxedClient, type KxedClientHost } from './kxed-client'
import { KxedInteractions, type KxedInteractionHost } from '../dom/interactions'
import { KxedEffects, KxedHooks } from '../extensions'
import { createWireMessage, type Command, type DispatchRequest, type KxedBrowser, type KxedCapabilities, type KxedDispose, type WireMessage } from '../protocol'
import { TransportManager } from '../transports'
import { CommandPump } from './command-pump'
import { RemountController } from './page-remount'
import { LivewirePageState } from './page-state'
import { ResponseApply } from './response-apply'
import type { KxedRequests } from './requests'

const EMPTY = Object.freeze({})

export class PageSession implements KxedClientHost, KxedInteractionHost {
  private readonly interactions: KxedInteractions
  private readonly transports: TransportManager
  private readonly effects: KxedEffects
  private readonly state = new LivewirePageState()
  private readonly pump: CommandPump
  private readonly remountController: RemountController
  private readonly responseApply: ResponseApply
  private readonly requests: KxedRequests
  private alpineReady = false
  readonly api: KxedBrowser

  constructor(private readonly hooks: KxedHooks) {
    this.interactions = new KxedInteractions(this)
    this.effects = new KxedEffects(hooks)
    this.transports = new TransportManager(
      () => this.state.endpoint,
      (response) => this.responseApply.receive(response),
      (eventId, error) => this.pump.failActive(eventId, error),
      {
        opened: () => this.pump.transportOpened(),
        disconnected: () => this.pump.transportDisconnected(),
        malformed: (error) => window.dispatchEvent(new CustomEvent('livewire:error', { detail: error })),
        exhausted: (attempts) => {
          // WS 退避耗尽即宣告该部署没有可用 WS：命令泵必须降级为 HTTP-only 继续工作，
          // 否则 'fatal' 只剩一条永远走不通的 WS 握手出口。
          this.pump.resumeDegraded()
          window.dispatchEvent(new CustomEvent('livewire:offline', { detail: { attempts } }))
        },
      },
    )
    this.pump = new CommandPump(hooks, this.transports, this.state, (command, id) => this.envelope(command, id))
    this.remountController = new RemountController({
      hooks,
      state: this.state,
      pump: this.pump,
      interactions: this.interactions,
      transports: this.transports,
      abortUploads: () => this.requests.abortUploads(),
    })
    this.responseApply = new ResponseApply(hooks, this.state, this.effects, this.interactions, this.pump, this.remountController)
    const client = new KxedClient(this, hooks)
    this.requests = client.request
    this.api = Object.freeze(client)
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
    return this.pump.enqueue({ scope: this.state.page, target, payload: EMPTY, kind: request.kind, loading: this.state.root(), replace, operation: 'batch', dispatch: request, preferredTransport: request.transport })
  }

  effect(kind: string, handler: (effect: Record<string, unknown>) => void): KxedDispose {
    return this.effects.register(kind, handler)
  }

  call(target: string, loading: HTMLElement, params: unknown[] = [], metadata: Record<string, unknown> = {}, updates: { path: string; value: unknown }[] = []) {
    return this.pump.enqueue({ scope: this.state.page, target, payload: EMPTY, kind: 'event', loading, replace: false, operation: 'batch', dispatch: { kind: 'event', transport: 'auto', updates: updates.map((update) => ({ path: update.path, value: update.value })), calls: [{ method: target, params, metadata }] } })
  }

  update(scope: string, target: string, value: unknown, loading: HTMLElement) {
    return this.pump.enqueue({ scope, target, payload: EMPTY, kind: 'event', loading, replace: true, operation: 'batch', dispatch: { kind: 'event', transport: 'auto', updates: [{ path: target, value }], calls: [] } })
  }

  navigate(url: string) {
    return this.pump.enqueue({ scope: this.state.page, target: url, payload: EMPTY, kind: 'navigate', loading: this.state.root(), replace: true, operation: 'none' })
  }

  remount() {
    return this.remountController.request()
  }

  private initializeAlpine() {
    if (this.alpineReady || !window.Alpine) return
    window.Alpine.magic('kxed', () => this.api)
    this.alpineReady = true
    this.effects.ready()
  }

  private drop() {
    this.pump.setClosed()
    this.remountController.stop()
    this.effects.clear()
    this.interactions.clear()
    this.pump.drain(new Error('Livewire page closed'))
    if (this.state.read()) {
      const outgoing = this.envelope({ scope: this.state.page, target: 'drop', payload: EMPTY, kind: 'drop', loading: null, replace: false, operation: 'none' })
      navigator.sendBeacon(this.state.endpoint, new Blob([JSON.stringify(outgoing)], { type: 'application/json' }))
    }
    this.transports.stop()
    this.hooks.emit('runtime.destroyed', { page: this.state.page })
    this.hooks.destroy()
  }
}
