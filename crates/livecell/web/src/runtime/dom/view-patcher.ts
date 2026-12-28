import type { WirePatchFrame, WirePatchOp } from '#runtime/protocol/index'
import { patchDomTree, type DomPatchOptions } from './dom-tree-patch'
import { captureUnconfirmedControls, ensureFormDirtyTracking, isControlUnconfirmed, restoreUnconfirmedControls } from './form-dirty'
import { applyOpInScope, applyWireOpInScope, type KxedViewPatchOp, type PatchApplyHost } from './patch-apply'
import { checkTemplateId, ensureGlobalImeTracking, isSafeAttrName, isSafeUrl, parseHtmlFragment } from './patch-guards'
import { createSlotScope, hydrateScope, type BlockAnchor, type SlotScope } from './patch-hydrate'
import { validateWireOpsInScope } from './patch-validate'

export type { DomPatchOptions, KxedViewPatchOp }
export { checkTemplateId, isSafeAttrName, isSafeUrl, patchDomTree }

export interface HydrateManifest {
  version?: number
  templateId?: number | string | null
  root_template?: number | string | null
  slot_count?: number
  seq?: number
}

export interface ViewPatcherOptions {
  templateId?: number | string | null
  initialSeq?: number
  reconnectBaseMs?: number
  onStateChange?: (state: 'open' | 'closed', seq: number) => void
  onPatch?: (seq: number) => void
  onSync?: (seq: number) => void
}

export class KxedViewPatcher {
  readonly #root: Element
  readonly #opts: ViewPatcherOptions
  readonly #rootScope: SlotScope = createSlotScope()
  readonly #templateHosts = new WeakMap<DocumentFragment, HTMLTemplateElement>()
  readonly #host: PatchApplyHost
  #templateId: number | string | null
  #seq: number
  #desynced = false
  #ws: WebSocket | null = null
  #sse: EventSource | null = null
  #transportUrl: string | null = null
  #transportKind: 'ws' | 'sse' = 'ws'
  #closed = false
  #timer: ReturnType<typeof setTimeout> | null = null
  #attempt = 0
  #lastMutatedScope: Element | null = null
  readonly refs: Map<number | string, Node> = this.#rootScope.refs
  readonly blocks: Map<string, BlockAnchor> = this.#rootScope.blocks

  constructor(root: Element, opts: ViewPatcherOptions = {}) {
    this.#root = root
    this.#opts = opts
    ensureGlobalImeTracking()
    ensureFormDirtyTracking()
    const manifest = this.#readManifest()
    this.#templateId = checkTemplateId(opts.templateId ?? manifest?.templateId ?? manifest?.root_template ?? null)
    this.#seq = opts.initialSeq ?? manifest?.seq ?? 0

    this.#host = {
      root: this.#root,
      templateHosts: this.#templateHosts,
      // IME 组合态由 document 级全局监听记录（isControlUnconfirmed 内部查询）。限制：根节点不在 document 里时收不到 composition 事件，组合中的控件不受保护。
      isProtected: (el, force) => !force && isControlUnconfirmed(el),
      applyFullSyncOp: (html, seq, templateId) => {
        if (!html && this.#root.childNodes.length > 0) return false
        if (templateId != null) this.#templateId = checkTemplateId(templateId)
        const captured = captureUnconfirmedControls(this.#root)
        this.#root.innerHTML = html || ''
        restoreUnconfirmedControls(this.#root, captured)
        this.hydrate()
        if (seq != null) this.#seq = seq
        return true
      },
      applyFullSyncWire: (html) => this.#applyFullSyncHtml(html, this.#seq),
      onRegionMutated: (el) => {
        if (!this.#lastMutatedScope) {
          this.#lastMutatedScope = el
        } else if (this.#lastMutatedScope !== el) {
          if (this.#lastMutatedScope.contains(el)) return
          if (el.contains(this.#lastMutatedScope)) this.#lastMutatedScope = el
          else this.#lastMutatedScope = this.#root
        }
      },
    }

    this.hydrate()
    // 实例经 window.Kxed.viewPatcher 交给页面脚本，可能被存进 Alpine 组件状态。Alpine 不代理不可扩展的对象，私有字段因此仍能访问。
    Object.preventExtensions(this)
  }

  #readManifest(): HydrateManifest | null {
    const script = this.#root.querySelector('script[type="application/json"][data-kx-hydrate]') ?? this.#root.parentElement?.querySelector('script[type="application/json"][data-kx-hydrate]') ?? document.querySelector('script[type="application/json"][data-kx-hydrate]')
    if (!script?.textContent) return null
    try {
      return JSON.parse(script.textContent) as HydrateManifest
    } catch {
      return null
    }
  }

  #applyFullSyncHtml(html: string, nextSeq: number): boolean {
    if (!html && this.#root.childNodes.length > 0) return false
    const frag = parseHtmlFragment(html, this.#root.parentNode)
    const firstEl = frag.firstElementChild
    const sameWrapper = firstEl !== null && frag.childElementCount === 1 && ((this.#root.id && firstEl.id === this.#root.id) || (this.#root.hasAttribute('data-livecell-id') && firstEl.getAttribute('data-livecell-id') === this.#root.getAttribute('data-livecell-id')))
    if (sameWrapper) {
      patchDomTree(this.#root, html)
    } else {
      const captured = captureUnconfirmedControls(this.#root)
      this.#root.innerHTML = html || ''
      restoreUnconfirmedControls(this.#root, captured)
    }
    this.hydrate()
    this.#seq = nextSeq
    return true
  }

  #markDesynced(reason: string): { ok: false; reason: string } {
    this.#desynced = true
    if (typeof window !== 'undefined') {
      const w = window as unknown as { __kxedPatchDesyncCount?: number; __kxedPatchDesyncLog?: Array<{ reason: string; seq: number }> }
      w.__kxedPatchDesyncCount = (w.__kxedPatchDesyncCount ?? 0) + 1
      ;(w.__kxedPatchDesyncLog ??= []).push({ reason, seq: this.#seq })
    }
    return { ok: false, reason }
  }

  #scheduleReconnect() {
    if (this.#closed || !this.#transportUrl) return
    const delay = Math.min(5000, (this.#opts.reconnectBaseMs || 100) * 2 ** this.#attempt++)
    this.#timer = setTimeout(() => {
      if (this.#transportUrl) this.connect(this.#transportUrl, this.#transportKind)
    }, delay)
  }

  get lastAppliedSeq(): number {
    return this.#seq
  }

  setSeq(seq: number) {
    this.#seq = seq
  }

  get templateId(): number | string | null {
    return this.#templateId
  }

  get isDesynced(): boolean {
    return this.#desynced
  }

  takeMutatedScope(): Element {
    const scope = this.#lastMutatedScope ?? this.#root
    this.#lastMutatedScope = null
    return scope
  }

  hydrate(): { refsCount: number; blocksCount: number } {
    this.#rootScope.refs.clear()
    this.#rootScope.textRanges.clear()
    this.#rootScope.blocks.clear()
    this.#rootScope.autoSlot = 0
    this.#rootScope.hasDuplicateKey = false
    this.#desynced = false
    hydrateScope(this.#rootScope, this.#root.firstChild, null, this.#templateHosts)
    if (this.#rootScope.hasDuplicateKey) this.#desynced = true
    return { refsCount: this.#rootScope.refs.size, blocksCount: this.#rootScope.blocks.size }
  }

  applyOp(op: KxedViewPatchOp): boolean {
    return applyOpInScope(this.#host, this.#rootScope, op, true)
  }

  applyBatch(ops: KxedViewPatchOp[], seq?: number): { ok: true; seq: number } | { ok: false; reason: string } {
    const hasFullSync = ops.some((op) => op.op === 'FullSync')
    if (this.#desynced && !hasFullSync) return { ok: false, reason: 'desynced' }
    if (!hasFullSync && seq != null && seq !== this.#seq + 1) return { ok: false, reason: 'seq_mismatch' }
    try {
      for (let i = 0; i < ops.length; i += 1) {
        if (!this.applyOp(ops[i])) {
          this.#desynced = true
          return { ok: false, reason: 'op_failed' }
        }
      }
    } catch {
      this.#desynced = true
      return { ok: false, reason: 'op_failed' }
    }
    if (seq != null) this.#seq = seq
    return { ok: true, seq: this.#seq }
  }

  applyWireOp(op: WirePatchOp): boolean {
    return applyWireOpInScope(this.#host, this.#rootScope, op)
  }

  applyFrame(frame: WirePatchFrame): { ok: true; seq: number } | { ok: false; reason: string } {
    this.#lastMutatedScope = null
    const fullSync = frame.ops.find((op): op is { FullSync: { html: string } } => 'FullSync' in op)
    if (fullSync) {
      if (!this.#applyFullSyncHtml(fullSync.FullSync.html, frame.next_seq)) {
        return this.#markDesynced('empty_full_sync')
      }
      this.#opts.onSync?.(this.#seq)
      return { ok: true, seq: this.#seq }
    }
    if (this.#desynced) return this.#markDesynced('desynced')
    if (frame.base_seq !== this.#seq) return this.#markDesynced('seq_mismatch')
    if (!validateWireOpsInScope(this.#root, this.#rootScope, frame.ops, this.#templateHosts)) {
      return this.#markDesynced('op_failed')
    }
    try {
      for (let i = 0; i < frame.ops.length; i += 1) {
        if (!applyWireOpInScope(this.#host, this.#rootScope, frame.ops[i])) {
          return this.#markDesynced('op_failed')
        }
      }
    } catch {
      return this.#markDesynced('op_failed')
    }
    this.#seq = frame.next_seq
    this.#opts.onPatch?.(this.#seq)
    return { ok: true, seq: this.#seq }
  }

  handleMessage(raw: string | Record<string, unknown>) {
    const msg = typeof raw === 'string' ? (JSON.parse(raw) as Record<string, unknown>) : raw
    if (msg.templateId != null) checkTemplateId(msg.templateId as number | string)
    if (msg.type === 'full_sync') {
      const ok = this.applyOp({
        op: 'FullSync',
        html: String((msg.html as string | undefined) || ''),
        seq: typeof msg.seq === 'number' ? msg.seq : undefined,
        templateId: msg.templateId as number | string | undefined,
      })
      if (ok) this.#opts.onSync?.(this.#seq)
      else {
        this.#desynced = true
        this.send({ type: 'resync', last_applied_seq: this.#seq, templateId: this.#templateId })
      }
    } else if (msg.type === 'patch') {
      const res = this.applyBatch((msg.ops as KxedViewPatchOp[]) || [], typeof msg.seq === 'number' ? msg.seq : undefined)
      if (!res.ok) this.send({ type: 'resync', last_applied_seq: this.#seq, templateId: this.#templateId })
      else this.#opts.onPatch?.(res.seq)
    }
  }

  connect(url: string, transport: 'ws' | 'sse' = 'ws') {
    this.#transportUrl = url
    this.#transportKind = transport
    this.#closed = false
    const fullUrl = url + (url.includes('?') ? '&' : '?') + 'last_applied_seq=' + encodeURIComponent(String(this.#seq))
    if (transport === 'sse') {
      const sse = new EventSource(fullUrl)
      this.#sse = sse
      sse.onopen = () => {
        this.#attempt = 0
        this.#opts.onStateChange?.('open', this.#seq)
      }
      sse.onmessage = (event) => this.handleMessage(event.data)
      sse.addEventListener('patch', (event) => this.handleMessage((event as MessageEvent).data))
      sse.addEventListener('full_sync', (event) => this.handleMessage((event as MessageEvent).data))
      sse.onerror = () => {
        this.#opts.onStateChange?.('closed', this.#seq)
        sse.close()
        this.#scheduleReconnect()
      }
      return
    }
    const ws = new WebSocket(fullUrl)
    this.#ws = ws
    ws.onopen = () => {
      this.#attempt = 0
      this.#opts.onStateChange?.('open', this.#seq)
    }
    ws.onmessage = (event) => this.handleMessage(event.data)
    ws.onclose = () => {
      this.#opts.onStateChange?.('closed', this.#seq)
      this.#scheduleReconnect()
    }
  }

  send(payload: string | Record<string, unknown>) {
    if (this.#ws?.readyState === 1) {
      this.#ws.send(typeof payload === 'string' ? payload : JSON.stringify(payload))
    }
  }

  disconnect() {
    this.#closed = true
    if (this.#timer) clearTimeout(this.#timer)
    this.#timer = null
    this.#ws?.close()
    this.#ws = null
    this.#sse?.close()
    this.#sse = null
  }

  destroy() {
    this.disconnect()
    this.refs.clear()
    this.blocks.clear()
  }
}

export function createViewPatcher(root: Element, options?: ViewPatcherOptions): KxedViewPatcher {
  return new KxedViewPatcher(root, options)
}
