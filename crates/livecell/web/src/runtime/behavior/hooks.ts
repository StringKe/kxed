import { modalStack } from '#runtime/dom/stack-manager'
import { reportError } from '#runtime/protocol/errors'
import { keepsClientValue } from '#runtime/dom/deferred-fields'
import { patchDomTree } from '#runtime/dom/dom-tree-patch'
import type { KxedViewPatchOp } from '#runtime/dom/patch-apply'
import { createViewPatcher, type KxedViewPatcher } from '#runtime/dom/view-patcher'
import type { WirePatchFrame } from '#runtime/protocol/index'
import type { KxedBrowser, KxedDirectiveHandler, KxedDispose, KxedHookHandler, KxedHookOptions, KxedPlugin } from './contract'
import { rememberFocus } from './focus-keeper'
import { KxedFrameScheduler } from './frame-scheduler'
import { holdLeaving } from '#runtime/ui/leaving'
import { isStreamPair, mergeStreamChildren } from '#runtime/dom/stream'
import { restoreTopLayer } from '#runtime/dom/top-layer'

interface HookEntry {
  handler: KxedHookHandler
  priority: number
  sequence: number
}

const CORE_PRIORITY = 1000

function ignoreMode(from: Node, to: Node) {
  if (!from || !to || typeof (from as Element).hasAttribute !== 'function' || typeof (to as Element).hasAttribute !== 'function') return null
  const fromEl = from as Element
  const toEl = to as Element
  if (!fromEl.hasAttribute('data-livecell-ignore') || !toEl.hasAttribute('data-livecell-ignore')) return null
  return toEl.getAttribute('data-livecell-ignore') === 'children' ? 'children' : 'self'
}

// crypto.randomUUID 在非 secure context 与部分运行时上缺失，按能力探测而不是 UA 判定；回退路径用同一个 CSPRNG 拼 RFC 4122 v4，两条路径的熵相同。
function randomToken() {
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

function datasetName(name: string) {
  return (
    'livecell' +
    name
      .split('-')
      .map((p) => p.charAt(0).toUpperCase() + p.slice(1))
      .join('')
  )
}

export class KxedHooks {
  readonly #hooks = new Map<string, Set<HookEntry>>()
  readonly #directives = new Map<string, { events: string[]; handler: KxedDirectiveHandler }>()
  readonly #listeners = new Map<string, EventListener>()
  readonly #plugins = new Map<string, KxedDispose>()
  readonly #patchers = new WeakMap<Element, KxedViewPatcher>()
  readonly #frames = new KxedFrameScheduler()
  #sequence = 0
  #hookSequence = 0

  #addHook(name: string, handler: KxedHookHandler, priority: number) {
    let entries = this.#hooks.get(name)
    if (!entries) {
      entries = new Set()
      this.#hooks.set(name, entries)
    }
    const entry = { handler, priority, sequence: this.#hookSequence++ }
    entries.add(entry)
    return () => {
      entries.delete(entry)
      if (entries.size === 0) this.#hooks.delete(name)
    }
  }

  #listen(eventName: string) {
    if (this.#listeners.has(eventName)) return
    const listener: EventListener = (event) => this.#dispatchDirective(eventName, event)
    this.#listeners.set(eventName, listener)
    document.addEventListener(eventName, listener)
  }

  #dispatchDirective(eventName: string, event: Event) {
    if (!(event.target instanceof Element)) return
    for (const [name, directive] of this.#directives) {
      if (!directive.events.includes(eventName)) continue
      const element = event.target.closest<HTMLElement>('[data-livecell-' + name + ']')
      if (!element) continue
      try {
        directive.handler(element, event, element.dataset[datasetName(name)] ?? '')
      } catch (error) {
        reportError(error)
      }
    }
  }

  // 弹窗先回到页面里的原位再记焦点：弹窗随它所在的行一起消失时，按行的位置找接替者。
  #beforeUpdate() {
    modalStack.suspendPortals()
    rememberFocus()
  }

  eventId() {
    return randomToken() + '-' + (++this.#sequence).toString(36)
  }

  hook(name: string, handler: KxedHookHandler, options: KxedHookOptions = {}): KxedDispose {
    return this.#addHook(name, handler, Math.max(-100, Math.min(100, options.priority ?? 0)))
  }

  core(name: string, handler: KxedHookHandler): KxedDispose {
    return this.#addHook(name, handler, CORE_PRIORITY)
  }

  emit(name: string, detail?: unknown) {
    const entries = this.#hooks.get(name)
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

  hydrateRoot(element: Element | null) {
    if (!element) return null
    const existing = this.#patchers.get(element)
    if (existing) {
      existing.hydrate()
      return existing
    }
    const hasManifest = Boolean(element.querySelector?.('script[type="application/json"][data-kx-hydrate]') ?? element.parentElement?.querySelector?.('script[type="application/json"][data-kx-hydrate]'))
    if (!hasManifest) return null
    const patcher = createViewPatcher(element)
    this.#patchers.set(element, patcher)
    return patcher
  }

  patch(target: string, element: Element, ops: KxedViewPatchOp[], seq?: number) {
    let patcher = this.#patchers.get(element)
    if (!patcher) {
      patcher = createViewPatcher(element)
      this.#patchers.set(element, patcher)
    }
    this.emit('morph.updating', { target, element, ops })
    this.#beforeUpdate()
    let applied = false
    try {
      const result = patcher.applyBatch(ops, seq)
      applied = result.ok
    } finally {
      modalStack.resumePortals()
      restoreTopLayer()
    }
    this.emit('morph.updated', { target, element })
    return applied
  }

  patchFrame(target: string, element: Element, frame: WirePatchFrame) {
    const fullSync = frame.ops.find((op): op is { FullSync: { html: string } } => 'FullSync' in op)
    if (fullSync?.FullSync.html) {
      this.morph(target, element, fullSync.FullSync.html)
      const current = document.getElementById('lc-' + target) ?? element
      let patcher = this.#patchers.get(current)
      if (!patcher) {
        patcher = createViewPatcher(current, { initialSeq: frame.next_seq })
        this.#patchers.set(current, patcher)
      } else {
        patcher.setSeq(frame.next_seq)
        patcher.hydrate()
      }
      return true
    }
    let patcher = this.#patchers.get(element)
    if (!patcher) {
      patcher = createViewPatcher(element)
      this.#patchers.set(element, patcher)
    }
    this.emit('morph.updating', { target, element, frame })
    this.#beforeUpdate()
    let applied = false
    let scope = element
    try {
      const result = patcher.applyFrame(frame)
      applied = result.ok
      if (applied) scope = patcher.takeMutatedScope()
    } finally {
      modalStack.resumePortals()
      restoreTopLayer()
    }
    this.emit('morph.updated', { target, element, scope })
    return applied
  }

  morph(target: string, element: Element, html: string) {
    this.emit('morph.updating', { target, element, html })
    this.#beforeUpdate()
    const restore = holdLeaving(target, element, html)
    const streams: Array<[Element, Element]> = []
    let updated = element
    try {
      const patchFn = typeof window !== 'undefined' && window.Kxed?.patchDomTree ? window.Kxed.patchDomTree : patchDomTree
      updated =
        patchFn(element, html, {
          added: (node) => {
            if (!element.isConnected && node instanceof Element) updated = node
          },
          key: (candidate) => candidate.getAttribute('data-kx-key') || candidate.getAttribute('data-livecell-key') || candidate.getAttribute('data-livecell-id') || candidate.id || null,
          updating: (from, to, skip, skipChildren) => {
            const ignored = ignoreMode(from, to)
            if (ignored === 'self') skip()
            else if (ignored === 'children') skipChildren()
            else if (isStreamPair(from, to)) {
              skipChildren()
              streams.push([from as Element, to as Element])
            } else if (keepsClientValue(from)) (to as Element).setAttribute('value', from.value)
          },
        }) || updated
      for (const [from, to] of streams) mergeStreamChildren(from, to)
      restore()
      const existingPatcher = this.#patchers.get(updated)
      if (existingPatcher) existingPatcher.hydrate()
      else this.hydrateRoot(updated)
    } finally {
      modalStack.resumePortals()
      restoreTopLayer()
    }
    this.emit('morph.updated', { target, element: updated })
  }

  frame(key: string, task: () => void) {
    this.#frames.schedule(key, task)
  }

  cancelFrame(key: string) {
    this.#frames.cancel(key)
  }

  use(api: KxedBrowser, plugin: KxedPlugin) {
    if (!/^[a-z][a-z0-9:_-]*$/.test(plugin.name)) throw new Error('Invalid Livecell plugin name')
    const installed = this.#plugins.get(plugin.name)
    if (installed) return installed
    const cleanup = plugin.setup(api)
    const dispose = () => {
      if (this.#plugins.get(plugin.name) !== dispose) return
      this.#plugins.delete(plugin.name)
      if (cleanup) cleanup()
    }
    this.#plugins.set(plugin.name, dispose)
    return dispose
  }

  destroy() {
    for (const dispose of this.#plugins.values()) dispose()
  }

  directive(name: string, events: string[], handler: KxedDirectiveHandler): KxedDispose {
    if (!/^[a-z][a-z0-9-]*$/.test(name) || events.length === 0) throw new Error('Invalid Livecell directive')
    const directive = { events: [...new Set(events)], handler }
    this.#directives.set(name, directive)
    for (const event of events) this.#listen(event)
    return () => {
      if (this.#directives.get(name) === directive) this.#directives.delete(name)
    }
  }
}
