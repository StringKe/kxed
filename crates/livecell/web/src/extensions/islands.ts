import { reportError } from '../client/errors'
import type { KxedResult } from '../protocol'
import type { KxedDispose, KxedHooks } from './hooks'

const ISLAND_SELECTOR = '[data-livecell-island-id][data-livecell-island-kind]'
const PAYLOAD_SELECTOR = 'script[data-livecell-island-payload]'
const MOUNT_SELECTOR = '[data-livecell-ignore]'
const EMPTY_EVENTS: readonly string[] = Object.freeze([])

export interface KxedIslandContext {
  readonly id: string
  readonly kind: string
  readonly element: HTMLElement
  readonly root: HTMLElement
  readonly events: readonly string[]
  emit(eventName: string, detail?: unknown): Promise<KxedResult>
}

export interface KxedIslandDriver<TInstance = unknown, TPayload = unknown> {
  mount(el: HTMLElement, payload: TPayload, ctx: KxedIslandContext): TInstance
  update?(instance: TInstance, payload: TPayload, ctx: KxedIslandContext): TInstance | void
  unmount?(instance: TInstance, el: HTMLElement): void
}

export type IslandEventEmitter = (eventName: string, detail: unknown, metadata: { island: string; kind: string }) => Promise<KxedResult>

interface MountedIsland {
  id: string
  kind: string
  hash: string
  root: HTMLElement
  mountEl: HTMLElement
  driver: KxedIslandDriver
  instance: unknown
}

// 管理所有客户端 JsIsland 的完整生命周期：首屏挂载、morph 刷新按 hash 增量 update 保活、节点摘除与页面关闭自动 unmount。
export class KxedIslands {
  private readonly drivers = new Map<string, KxedIslandDriver>()
  private readonly mounted = new Map<HTMLElement, MountedIsland>()
  private readonly cleanups: KxedDispose[] = []
  private observer: MutationObserver | null = null
  private destroyed = false

  constructor(
    private readonly hooks: KxedHooks,
    private readonly emitEvent: IslandEventEmitter,
  ) {}

  start() {
    this.cleanups.push(
      this.hooks.core('morph.updated', () => this.reconcile()),
      this.hooks.core('runtime.destroyed', () => this.destroy()),
    )
    if (typeof document !== 'undefined' && typeof document.addEventListener === 'function' && document.readyState === 'loading') {
      const onReady = () => this.reconcile()
      document.addEventListener('DOMContentLoaded', onReady, { once: true })
      this.cleanups.push(() => document.removeEventListener('DOMContentLoaded', onReady))
    } else {
      this.reconcile()
    }
  }

  register<TInstance = unknown, TPayload = unknown>(kind: string, driver: KxedIslandDriver<TInstance, TPayload>): KxedDispose {
    if (!kind || typeof kind !== 'string') throw new Error('Livecell island kind is required')
    if (!driver || typeof driver.mount !== 'function') throw new Error('Livecell island driver requires a mount function')
    const normalized = driver as KxedIslandDriver
    if (this.drivers.has(kind)) this.unmountKind(kind)
    this.drivers.set(kind, normalized)
    if (!this.destroyed) this.reconcile()
    return () => {
      if (this.drivers.get(kind) !== normalized) return
      this.drivers.delete(kind)
      this.unmountKind(kind)
    }
  }

  reconcile(scope?: ParentNode) {
    if (this.destroyed) return
    this.pruneDisconnected()
    const target = scope || (typeof document !== 'undefined' ? document : null)
    if (!target || typeof target.querySelectorAll !== 'function') return
    const nodes = Array.from(target.querySelectorAll<HTMLElement>(ISLAND_SELECTOR))
    if (typeof HTMLElement === 'function' && scope instanceof HTMLElement && typeof scope.matches === 'function' && scope.matches(ISLAND_SELECTOR)) nodes.unshift(scope)
    for (const root of nodes) this.syncRoot(root)
    this.syncObserver()
  }

  destroy() {
    if (this.destroyed) return
    this.destroyed = true
    for (const cleanup of this.cleanups.splice(0)) cleanup()
    this.disconnectObserver()
    for (const entry of Array.from(this.mounted.values())) this.unmountEntry(entry)
    this.drivers.clear()
  }

  private syncRoot(root: HTMLElement) {
    const id = root.getAttribute('data-livecell-island-id') || ''
    const kind = root.getAttribute('data-livecell-island-kind') || ''
    if (!id || !kind) return
    const hash = root.getAttribute('data-livecell-island-hash') || ''
    const mountEl = resolveMountElement(root)
    const existing = this.mounted.get(root)
    if (existing) {
      if (existing.kind !== kind || existing.mountEl !== mountEl) {
        this.unmountEntry(existing)
        this.mountRoot(root, id, kind, hash, mountEl)
        return
      }
      existing.id = id
      if (existing.hash === hash) return
      const decoded = readPayload(root)
      if (!decoded.ok) return
      if (typeof existing.driver.update === 'function') {
        const ctx = this.createContext(root, mountEl)
        try {
          const next = existing.driver.update(existing.instance, decoded.value, ctx)
          if (next !== undefined) existing.instance = next
          existing.hash = hash
        } catch (error) {
          reportError(error)
        }
        return
      }
      this.unmountEntry(existing)
      this.mountRoot(root, id, kind, hash, mountEl)
      return
    }
    this.mountRoot(root, id, kind, hash, mountEl)
  }

  private mountRoot(root: HTMLElement, id: string, kind: string, hash: string, mountEl: HTMLElement) {
    const driver = this.drivers.get(kind)
    if (!driver) return
    const decoded = readPayload(root)
    if (!decoded.ok) return
    const ctx = this.createContext(root, mountEl)
    try {
      const instance = driver.mount(mountEl, decoded.value, ctx)
      this.mounted.set(root, { id, kind, hash, root, mountEl, driver, instance })
    } catch (error) {
      reportError(error)
    }
  }

  private createContext(root: HTMLElement, mountEl: HTMLElement): KxedIslandContext {
    const allowed = readEvents(root)
    const id = root.getAttribute('data-livecell-island-id') || ''
    const kind = root.getAttribute('data-livecell-island-kind') || ''
    return {
      id,
      kind,
      element: mountEl,
      root,
      events: allowed ? Object.freeze([...allowed]) : EMPTY_EVENTS,
      emit: (eventName: string, detail?: unknown) => {
        if (!eventName || typeof eventName !== 'string') return Promise.reject(new Error('Livecell island event name is required'))
        const currentAllowed = readEvents(root)
        if (currentAllowed !== null && !currentAllowed.includes(eventName)) {
          return Promise.reject(new Error('Undeclared Livecell island event: ' + eventName))
        }
        const currentId = root.getAttribute('data-livecell-island-id') || id
        const currentKind = root.getAttribute('data-livecell-island-kind') || kind
        return this.emitEvent(eventName, detail, { island: currentId, kind: currentKind })
      },
    }
  }

  private pruneDisconnected() {
    for (const entry of Array.from(this.mounted.values())) {
      if (!entry.root.isConnected || !entry.mountEl.isConnected) this.unmountEntry(entry)
    }
    this.syncObserver()
  }

  private unmountKind(kind: string) {
    for (const entry of Array.from(this.mounted.values())) {
      if (entry.kind === kind) this.unmountEntry(entry)
    }
    this.syncObserver()
  }

  private unmountEntry(entry: MountedIsland) {
    this.mounted.delete(entry.root)
    if (typeof entry.driver.unmount !== 'function') return
    try {
      entry.driver.unmount(entry.instance, entry.mountEl)
    } catch (error) {
      reportError(error)
    }
  }

  private syncObserver() {
    if (this.mounted.size === 0) {
      this.disconnectObserver()
      return
    }
    if (this.observer || typeof MutationObserver !== 'function' || typeof document === 'undefined' || !document.documentElement) return
    this.observer = new MutationObserver((records) => {
      if (records.some((record) => record.removedNodes.length > 0)) this.pruneDisconnected()
    })
    this.observer.observe(document.documentElement, { childList: true, subtree: true })
  }

  private disconnectObserver() {
    if (!this.observer) return
    this.observer.disconnect()
    this.observer = null
  }
}

function resolveMountElement(root: HTMLElement): HTMLElement {
  if (typeof root.querySelector === 'function') {
    const slot = root.querySelector<HTMLElement>(MOUNT_SELECTOR)
    if (slot) return slot
  }
  return root
}

function readPayload(root: HTMLElement): { ok: true; value: unknown } | { ok: false } {
  let raw: string | null = null
  if (typeof root.querySelector === 'function') {
    const script = root.querySelector<HTMLScriptElement>(PAYLOAD_SELECTOR)
    if (script) raw = script.textContent ?? ''
  }
  if (raw === null) raw = root.getAttribute('data-livecell-island-payload')
  if (raw === null) return { ok: true, value: null }
  const trimmed = raw.trim()
  if (!trimmed) return { ok: true, value: null }
  try {
    return { ok: true, value: JSON.parse(trimmed) }
  } catch (error) {
    reportError(error)
    return { ok: false }
  }
}

function readEvents(root: HTMLElement): string[] | null {
  const raw = root.getAttribute('data-livecell-island-events')
  if (raw === null) return null
  try {
    const parsed = JSON.parse(raw)
    if (!Array.isArray(parsed)) return []
    return parsed.filter((item): item is string => typeof item === 'string' && item.length > 0)
  } catch {
    return []
  }
}
