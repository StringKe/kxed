import { reportError } from '#runtime/protocol/errors'
import type { KxedResult } from '#runtime/protocol/index'
import type { KxedDispose, KxedIslandContext, KxedIslandDriver } from '#runtime/behavior/contract'
import type { KxedHooks } from '#runtime/behavior/hooks'

const ISLAND_SELECTOR = '[data-livecell-island-id][data-livecell-island-kind]'
const PAYLOAD_SELECTOR = 'script[data-livecell-island-payload]'
const MOUNT_SELECTOR = '[data-livecell-ignore]'
const EMPTY_EVENTS: readonly string[] = Object.freeze([])
const ERROR_CLASS = 'kxed-island-error'
const READY_ATTRIBUTE = 'data-livecell-island-ready'
// 服务端渲染的岛屿按页面语言带 data-livecell-island-error，这条只给手写标记兜底。
const DEFAULT_ERROR_TEXT = 'This content could not be loaded.'
const MISSING_DRIVER_GRACE_MS = 1_000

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
  readonly #hooks: KxedHooks
  readonly #emitEvent: IslandEventEmitter
  readonly #drivers = new Map<string, KxedIslandDriver>()
  readonly #mounted = new Map<HTMLElement, MountedIsland>()
  readonly #cleanups: KxedDispose[] = []
  readonly #lifetime = new AbortController()
  #observer: MutationObserver | null = null
  #failed = new WeakMap<HTMLElement, { kind: string; hash: string; driver: KxedIslandDriver | undefined }>()
  #driverTimer: ReturnType<typeof setTimeout> | null = null
  #destroyed = false

  constructor(hooks: KxedHooks, emitEvent: IslandEventEmitter) {
    this.#hooks = hooks
    this.#emitEvent = emitEvent
  }

  #syncRoot(root: HTMLElement) {
    const id = root.getAttribute('data-livecell-island-id') ?? ''
    const kind = root.getAttribute('data-livecell-island-kind') ?? ''
    if (!id || !kind) return
    const hash = root.getAttribute('data-livecell-island-hash') ?? ''
    const mountEl = resolveMountElement(root)
    const existing = this.#mounted.get(root)
    if (existing) {
      if (existing.kind === kind && existing.mountEl === mountEl) {
        existing.id = id
        if (existing.hash === hash) return
        const { driver } = existing
        if (typeof driver.update === 'function') {
          const decoded = readPayload(root)
          if (!decoded.ok) {
            this.#fail(root, mountEl, driver, decoded.error)
            return
          }
          existing.hash = hash
          try {
            const next = driver.update(existing.instance, decoded.value, this.#createContext(root, mountEl, driver))
            if (next !== undefined) existing.instance = next
          } catch (error) {
            this.#fail(root, mountEl, driver, error)
          }
          return
        }
      }
      this.#unmountEntry(existing)
    }
    this.#mountRoot(root, id, kind, hash, mountEl)
  }

  #mountRoot(root: HTMLElement, id: string, kind: string, hash: string, mountEl: HTMLElement) {
    const driver = this.#drivers.get(kind)
    // 同一份参数和同一个驱动失败过就不再重试，否则每次 morph 都重报一次。
    if (this.#hasFailed(root, kind, hash, driver)) return
    if (!driver) {
      this.#awaitDriver()
      return
    }
    this.#failed.delete(root)
    mountEl.querySelector?.(`:scope > .${ERROR_CLASS}`)?.remove()
    const decoded = readPayload(root)
    if (!decoded.ok) {
      this.#fail(root, mountEl, driver, decoded.error)
      return
    }
    try {
      const instance = driver.mount(mountEl, decoded.value, this.#createContext(root, mountEl, driver))
      // mount 里同步调用了 ctx.fail：实例不登记，直接交还给驱动释放。
      if (this.#failed.has(root)) {
        driver.unmount?.(instance, mountEl)
        return
      }
      this.#mounted.set(root, { id, kind, hash, root, mountEl, driver, instance })
      mountEl.setAttribute(READY_ATTRIBUTE, '')
    } catch (error) {
      this.#fail(root, mountEl, driver, error)
    }
  }

  #hasFailed(root: HTMLElement, kind: string, hash: string, driver: KxedIslandDriver | undefined) {
    const failed = this.#failed.get(root)
    return failed?.kind === kind && failed.hash === hash && failed.driver === driver
  }

  #fail(root: HTMLElement, mountEl: HTMLElement, driver: KxedIslandDriver | undefined, error: unknown) {
    const entry = this.#mounted.get(root)
    if (entry) this.#unmountEntry(entry)
    this.#failed.set(root, { kind: root.getAttribute('data-livecell-island-kind') ?? '', hash: root.getAttribute('data-livecell-island-hash') ?? '', driver })
    const message = document.createElement('div')
    message.className = ERROR_CLASS
    message.setAttribute('role', 'alert')
    message.textContent = root.getAttribute('data-livecell-island-error') || DEFAULT_ERROR_TEXT
    // 没有独立挂载槽时不能清空 root，参数脚本还在里面。
    if (mountEl === root) mountEl.append(message)
    else mountEl.replaceChildren(message)
    reportError(error)
  }

  // 应用脚本可能晚于 runtime 注册驱动：页面加载完并过了宽限期仍没有驱动才算缺失。
  #awaitDriver() {
    if (this.#driverTimer !== null) return
    this.#driverTimer = setTimeout(() => {
      this.#driverTimer = null
      this.#failMissingDrivers()
    }, MISSING_DRIVER_GRACE_MS)
  }

  #failMissingDrivers() {
    if (document.readyState !== 'complete') {
      window.addEventListener('load', () => this.#awaitDriver(), { once: true, signal: this.#lifetime.signal })
      return
    }
    for (const root of document.querySelectorAll<HTMLElement>(ISLAND_SELECTOR)) {
      const kind = root.getAttribute('data-livecell-island-kind') ?? ''
      const hash = root.getAttribute('data-livecell-island-hash') ?? ''
      if (!kind || this.#drivers.has(kind) || this.#hasFailed(root, kind, hash, undefined)) continue
      this.#fail(root, resolveMountElement(root), undefined, new Error(`Livecell island driver is not registered: ${kind}`))
    }
  }

  #createContext(root: HTMLElement, mountEl: HTMLElement, driver: KxedIslandDriver): KxedIslandContext {
    const allowed = readEvents(root)
    const id = root.getAttribute('data-livecell-island-id') ?? ''
    const kind = root.getAttribute('data-livecell-island-kind') ?? ''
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
        return this.#emitEvent(eventName, detail, { island: currentId, kind: currentKind })
      },
      fail: (error: unknown) => {
        if (!this.#destroyed && root.isConnected && this.#drivers.get(kind) === driver) this.#fail(root, mountEl, driver, error)
      },
    }
  }

  #pruneDisconnected() {
    for (const entry of Array.from(this.#mounted.values())) {
      if (!entry.root.isConnected || !entry.mountEl.isConnected) this.#unmountEntry(entry)
    }
    this.#syncObserver()
  }

  #unmountKind(kind: string) {
    for (const entry of Array.from(this.#mounted.values())) {
      if (entry.kind === kind) this.#unmountEntry(entry)
    }
    this.#syncObserver()
  }

  #unmountEntry(entry: MountedIsland) {
    this.#mounted.delete(entry.root)
    entry.mountEl.removeAttribute(READY_ATTRIBUTE)
    if (typeof entry.driver.unmount !== 'function') return
    try {
      entry.driver.unmount(entry.instance, entry.mountEl)
    } catch (error) {
      reportError(error)
    }
  }

  #syncObserver() {
    if (this.#mounted.size === 0) {
      this.#disconnectObserver()
      return
    }
    if (this.#observer || typeof MutationObserver !== 'function' || typeof document === 'undefined' || !document.documentElement) return
    this.#observer = new MutationObserver((records) => {
      if (records.some((record) => record.removedNodes.length > 0)) this.#pruneDisconnected()
    })
    this.#observer.observe(document.documentElement, { childList: true, subtree: true })
  }

  #disconnectObserver() {
    if (!this.#observer) return
    this.#observer.disconnect()
    this.#observer = null
  }

  start() {
    this.#cleanups.push(
      this.#hooks.core('morph.updated', () => this.reconcile()),
      this.#hooks.core('runtime.destroyed', () => this.destroy()),
    )
    if (typeof document !== 'undefined' && typeof document.addEventListener === 'function' && document.readyState === 'loading') {
      document.addEventListener('DOMContentLoaded', () => this.reconcile(), { once: true, signal: this.#lifetime.signal })
    } else {
      this.reconcile()
    }
  }

  register<TInstance = unknown, TPayload = unknown>(kind: string, driver: KxedIslandDriver<TInstance, TPayload>): KxedDispose {
    if (!kind || typeof kind !== 'string') throw new Error('Livecell island kind is required')
    if (!driver || typeof driver.mount !== 'function') throw new Error('Livecell island driver requires a mount function')
    const normalized = driver as KxedIslandDriver
    if (this.#drivers.has(kind)) this.#unmountKind(kind)
    this.#drivers.set(kind, normalized)
    if (!this.#destroyed) this.reconcile()
    return () => {
      if (this.#drivers.get(kind) !== normalized) return
      this.#drivers.delete(kind)
      this.#unmountKind(kind)
    }
  }

  reconcile(scope?: ParentNode) {
    if (this.#destroyed) return
    this.#pruneDisconnected()
    const target = scope ?? (typeof document !== 'undefined' ? document : null)
    if (!target || typeof target.querySelectorAll !== 'function') return
    const nodes = Array.from(target.querySelectorAll<HTMLElement>(ISLAND_SELECTOR))
    if (typeof HTMLElement === 'function' && scope instanceof HTMLElement && typeof scope.matches === 'function' && scope.matches(ISLAND_SELECTOR)) nodes.unshift(scope)
    for (const root of nodes) this.#syncRoot(root)
    this.#syncObserver()
  }

  destroy() {
    if (this.#destroyed) return
    this.#destroyed = true
    this.#lifetime.abort()
    if (this.#driverTimer !== null) clearTimeout(this.#driverTimer)
    for (const cleanup of this.#cleanups.splice(0)) cleanup()
    this.#disconnectObserver()
    for (const entry of Array.from(this.#mounted.values())) this.#unmountEntry(entry)
    this.#drivers.clear()
  }
}

function resolveMountElement(root: HTMLElement): HTMLElement {
  if (typeof root.querySelector === 'function') {
    const slot = root.querySelector<HTMLElement>(MOUNT_SELECTOR)
    if (slot) return slot
  }
  return root
}

function readPayload(root: HTMLElement): { ok: true; value: unknown } | { ok: false; error: unknown } {
  let raw: string | null = null
  if (typeof root.querySelector === 'function') {
    const script = root.querySelector<HTMLScriptElement>(PAYLOAD_SELECTOR)
    if (script) raw = script.textContent ?? ''
  }
  raw ??= root.getAttribute('data-livecell-island-payload')
  if (raw === null) return { ok: true, value: null }
  const trimmed = raw.trim()
  if (!trimmed) return { ok: true, value: null }
  try {
    return { ok: true, value: JSON.parse(trimmed) }
  } catch (error) {
    return { ok: false, error }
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
