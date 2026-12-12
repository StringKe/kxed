import { modalStack } from '../dom/stack-manager'
import { reportError } from '../client/errors'
import { keepsClientValue } from '../dom/deferred-fields'
import type { KxedThemeControl } from '../dom/theme'
import { createViewPatcher, patchDomTree, type KxedViewPatchOp, type KxedViewPatcher } from '../dom/view-patcher'
import type { KxedRequestBrowser, KxedResult, WirePatchFrame } from '../protocol'
import type { KxedIslandDriver } from './islands'
import { holdLeaving } from './leaving'
import { isStreamPair, mergeStreamChildren } from './stream'

// 第三方脚本注册插件时收到的对象。它描述 runtime 对插件承诺的调用面，因此与插件合同同层；KxedClient 是它的唯一实现。
export interface KxedBrowser {
  readonly request: KxedRequestBrowser
  readonly fields: KxedFieldState
  // 深色模式控制面，同时以 Alpine magic `$theme` 暴露给页面上的切换按钮。
  readonly theme: KxedThemeControl
  send(target: string, payload?: Record<string, unknown>): Promise<KxedResult>
  navigate(url: string): Promise<KxedResult>
  // 切换界面语言，返回服务端规范化后的标签；不在可协商集合里的语言被拒绝。
  setLocale(locale: string): Promise<string>
  effect(kind: string, handler: (effect: Record<string, unknown>) => void): KxedDispose
  hook(name: string, handler: KxedHookHandler, options?: KxedHookOptions): KxedDispose
  directive(name: string, events: string[], handler: KxedDirectiveHandler): KxedDispose
  registerIsland<TInstance = unknown, TPayload = unknown>(kind: string, driver: KxedIslandDriver<TInstance, TPayload>): KxedDispose
  use(plugin: KxedPlugin): KxedDispose
}

// 字段读写的窄面，只有 get 与 set，同时以 Alpine magic `$get` / `$set` 暴露。
// 读写都不发请求：值取自已渲染控件、set 的本地暂存与服务端 store 快照。
export interface KxedFieldState {
  // 路径超出 store 结构上限或含原型污染段时返回 undefined。安全边界：调用它的 Alpine 表达式字符串由服务端 Rust 生成，绝不能拼接用户输入，拼接等于把 XSS 送进求值器。
  get(path: string): unknown
  // 同步更新绑定控件与本地暂存，暂存值随下一次动作批次与重挂回传服务端；
  // 路径被结构上限拒绝时返回 false 且不写任何一侧。禁止拼接用户输入的约束同样成立。
  set(path: string, value: unknown): boolean
}

export interface KxedPlugin {
  name: string
  setup(kxed: KxedBrowser): void | KxedDispose
}

export interface KxedHookOptions {
  priority?: number
}

export type KxedHookHandler = (detail: unknown) => void
export type KxedDirectiveHandler = (element: HTMLElement, event: Event, expression: string) => void
export type KxedDispose = () => void

interface HookEntry {
  handler: KxedHookHandler
  priority: number
  sequence: number
}

const CORE_PRIORITY = 1000

// 隐藏标签页暂停 rAF：此时改用 microtask 提交，已排队的帧在页面转入隐藏时立即提交，否则响应应用链会停在 morph 提交上无界堆积，回到前台时在途命令已超时。
class KxedFrameScheduler {
  private readonly tasks = new Map<string, () => void>()
  private frame: number | null = null
  private microtask = false
  private watching = false

  schedule(key: string, task: () => void) {
    this.tasks.set(key, task)
    if (this.frame !== null || this.microtask) return
    if (pageHidden()) {
      this.microtask = true
      queueMicrotask(() => this.flush())
      return
    }
    this.watchVisibility()
    this.frame = requestAnimationFrame(() => this.flush())
  }

  cancel(key: string) {
    this.tasks.delete(key)
    if (this.tasks.size !== 0 || this.frame === null) return
    cancelAnimationFrame(this.frame)
    this.frame = null
  }

  private watchVisibility() {
    if (this.watching || typeof document === 'undefined' || typeof document.addEventListener !== 'function') return
    this.watching = true
    document.addEventListener('visibilitychange', () => {
      if (!pageHidden() || this.frame === null) return
      cancelAnimationFrame(this.frame)
      this.flush()
    })
  }

  private flush() {
    this.frame = null
    this.microtask = false
    const tasks = [...this.tasks.values()]
    this.tasks.clear()
    for (const task of tasks) {
      try {
        task()
      } catch (error) {
        reportError(error)
      }
    }
  }
}

function pageHidden() {
  return typeof document !== 'undefined' && document.visibilityState === 'hidden'
}

function ignoreMode(from: Node, to: Node): 'self' | 'children' | null {
  if (!from || !to || typeof (from as Element).hasAttribute !== 'function' || typeof (to as Element).hasAttribute !== 'function') return null
  const fromEl = from as Element
  const toEl = to as Element
  if (!fromEl.hasAttribute('data-livecell-ignore') || !toEl.hasAttribute('data-livecell-ignore')) return null
  return toEl.getAttribute('data-livecell-ignore') === 'children' ? 'children' : 'self'
}

export class KxedHooks {
  private readonly hooks = new Map<string, Set<HookEntry>>()
  private readonly directives = new Map<string, { events: string[]; handler: KxedDirectiveHandler }>()
  private readonly listeners = new Map<string, EventListener>()
  private readonly plugins = new Map<string, KxedDispose>()
  private readonly patchers = new WeakMap<Element, KxedViewPatcher>()
  private readonly frames = new KxedFrameScheduler()
  private sequence = 0
  private hookSequence = 0

  eventId() {
    return this.randomToken() + '-' + (++this.sequence).toString(36)
  }

  // crypto.randomUUID 在非 secure context 与部分运行时上缺失，按能力探测而不是 UA 判定；回退路径用同一个 CSPRNG 拼 RFC 4122 v4，两条路径的熵相同。
  private randomToken() {
    if (typeof crypto?.randomUUID === 'function') return crypto.randomUUID()
    const bytes = new Uint8Array(16)
    crypto.getRandomValues(bytes)
    bytes[6] = (bytes[6] & 15) | 64
    bytes[8] = (bytes[8] & 63) | 128
    const hex = '0123456789abcdef'
    let value = ''
    for (let index = 0; index < bytes.length; index += 1) {
      const byte = bytes[index]
      value += hex[byte >> 4] + hex[byte & 15]
    }
    return value
  }

  hook(name: string, handler: KxedHookHandler, options: KxedHookOptions = {}): KxedDispose {
    return this.addHook(name, handler, Math.max(-100, Math.min(100, options.priority || 0)))
  }

  core(name: string, handler: KxedHookHandler): KxedDispose {
    return this.addHook(name, handler, CORE_PRIORITY)
  }

  private addHook(name: string, handler: KxedHookHandler, priority: number): KxedDispose {
    let entries = this.hooks.get(name)
    if (!entries) {
      entries = new Set()
      this.hooks.set(name, entries)
    }
    const entry = { handler, priority, sequence: this.hookSequence++ }
    entries.add(entry)
    return () => {
      entries!.delete(entry)
      if (entries!.size === 0) this.hooks.delete(name)
    }
  }

  emit(name: string, detail?: unknown) {
    const entries = this.hooks.get(name)
    if (entries) {
      const ordered = [...entries].sort((left, right) => right.priority - left.priority || left.sequence - right.sequence)
      for (const entry of ordered) {
        try {
          entry.handler(detail)
        } catch (error) {
          reportError(error)
        }
      }
    }
    window.dispatchEvent(new CustomEvent('kxed:' + name, { detail }))
  }

  hydrateRoot(element: Element | null): KxedViewPatcher | null {
    if (!element) return null
    const existing = this.patchers.get(element)
    if (existing) {
      existing.hydrate()
      return existing
    }
    const hasManifest = Boolean(element.querySelector('script[type="application/json"][data-kx-hydrate]') || element.parentElement?.querySelector('script[type="application/json"][data-kx-hydrate]'))
    if (!hasManifest) return null
    const patcher = createViewPatcher(element)
    this.patchers.set(element, patcher)
    return patcher
  }

  patch(target: string, element: Element, ops: KxedViewPatchOp[], seq?: number): boolean {
    let patcher = this.patchers.get(element)
    if (!patcher) {
      patcher = createViewPatcher(element)
      this.patchers.set(element, patcher)
    }
    this.emit('morph.updating', { target, element, ops })
    modalStack.suspendPortals()
    let applied = false
    try {
      const result = patcher.applyBatch(ops, seq)
      applied = result.ok
    } finally {
      modalStack.resumePortals()
    }
    this.emit('morph.updated', { target, element })
    return applied
  }

  patchFrame(target: string, element: Element, frame: WirePatchFrame): boolean {
    const fullSync = frame.ops.find((op): op is { FullSync: { html: string } } => 'FullSync' in op)
    if (fullSync && fullSync.FullSync.html) {
      this.morph(target, element, fullSync.FullSync.html)
      const current = document.getElementById('lc-' + target) || element
      let patcher = this.patchers.get(current)
      if (!patcher) {
        patcher = createViewPatcher(current, { initialSeq: frame.next_seq })
        this.patchers.set(current, patcher)
      } else {
        patcher.setSeq(frame.next_seq)
        patcher.hydrate()
      }
      return true
    }
    let patcher = this.patchers.get(element)
    if (!patcher) {
      patcher = createViewPatcher(element)
      this.patchers.set(element, patcher)
    }
    this.emit('morph.updating', { target, element, frame })
    modalStack.suspendPortals()
    let applied = false
    try {
      const result = patcher.applyFrame(frame)
      applied = result.ok
    } finally {
      modalStack.resumePortals()
    }
    this.emit('morph.updated', { target, element })
    return applied
  }

  morph(target: string, element: Element, html: string) {
    this.emit('morph.updating', { target, element, html })
    modalStack.suspendPortals()
    const restore = holdLeaving(target, element, html)
    const streams: Array<[Element, Element]> = []
    let updated = element
    try {
      const patchFn = typeof window !== 'undefined' && window.Kxed?.patchDomTree ? window.Kxed.patchDomTree : patchDomTree
      updated = patchFn(element, html, {
        added: (node) => {
          if (!element.isConnected && node instanceof Element) updated = node
        },
        key: (candidate) => candidate.getAttribute('data-kx-key') || candidate.getAttribute('data-livecell-key') || candidate.getAttribute('data-livecell-id') || candidate.id || null,
        updating: (from, to, skip, skipChildren) => {
          const ignored = ignoreMode(from, to)
          if (ignored === 'self') skip()
          else if (ignored === 'children' || from.nodeName === 'TRIX-EDITOR') skipChildren()
          else if (isStreamPair(from, to)) {
            skipChildren()
            streams.push([from as Element, to as Element])
          } else if (keepsClientValue(from)) (to as Element).setAttribute('value', from.value)
        },
      })
      for (const [from, to] of streams) mergeStreamChildren(from, to)
      restore()
      const existingPatcher = this.patchers.get(updated)
      if (existingPatcher) existingPatcher.hydrate()
      else this.hydrateRoot(updated)
    } finally {
      modalStack.resumePortals()
    }
    this.emit('morph.updated', { target, element: updated })
  }

  frame(key: string, task: () => void) {
    this.frames.schedule(key, task)
  }

  cancelFrame(key: string) {
    this.frames.cancel(key)
  }

  use(api: KxedBrowser, plugin: KxedPlugin): KxedDispose {
    if (!/^[a-z][a-z0-9:_-]*$/.test(plugin.name)) throw new Error('Invalid Livecell plugin name')
    const installed = this.plugins.get(plugin.name)
    if (installed) return installed
    const cleanup = plugin.setup(api)
    const dispose = () => {
      if (this.plugins.get(plugin.name) !== dispose) return
      this.plugins.delete(plugin.name)
      if (cleanup) cleanup()
    }
    this.plugins.set(plugin.name, dispose)
    return dispose
  }

  destroy() {
    for (const dispose of this.plugins.values()) dispose()
  }

  directive(name: string, events: string[], handler: KxedDirectiveHandler): KxedDispose {
    if (!/^[a-z][a-z0-9-]*$/.test(name) || events.length === 0) throw new Error('Invalid Livecell directive')
    const directive = { events: [...new Set(events)], handler }
    this.directives.set(name, directive)
    for (const event of events) this.listen(event)
    return () => {
      if (this.directives.get(name) === directive) this.directives.delete(name)
    }
  }

  private listen(eventName: string) {
    if (this.listeners.has(eventName)) return
    const listener: EventListener = (event) => this.dispatchDirective(eventName, event)
    this.listeners.set(eventName, listener)
    document.addEventListener(eventName, listener)
  }

  private dispatchDirective(eventName: string, event: Event) {
    if (!(event.target instanceof Element)) return
    for (const [name, directive] of this.directives) {
      if (!directive.events.includes(eventName)) continue
      const element = event.target.closest<HTMLElement>('[data-livecell-' + name + ']')
      if (!element) continue
      try {
        directive.handler(element, event, element.dataset[this.datasetName(name)] || '')
      } catch (error) {
        reportError(error)
      }
    }
  }

  private datasetName(name: string) {
    return (
      'livecell' +
      name
        .split('-')
        .map((part) => part.charAt(0).toUpperCase() + part.slice(1))
        .join('')
    )
  }
}
