import type { WireKeyedPatchOp, WireListKey, WirePatchFrame, WirePatchOp } from '../protocol'

const TEXT_NODE = 3
const COMMENT_NODE = 8
const ELEMENT_NODE = 1
const FORM_TAGS = new Set(['INPUT', 'TEXTAREA', 'SELECT'])
const URL_ATTRS = new Set(['href', 'src', 'action', 'formaction', 'xlink:href', 'poster'])
const SAFE_ATTR_NAME_RE = /^[a-zA-Z_:@][a-zA-Z0-9_.:@-]*$/
const SAFE_DATA_IMAGE_RE = /^data:image\/(?:png|jpe?g|gif|webp|avif);base64,[a-zA-Z0-9+/=\s]+$/i

const globalComposing = new WeakSet<Element>()
let globalImeHooked = false

function ensureGlobalImeTracking() {
  if (globalImeHooked || typeof document === 'undefined' || typeof document.addEventListener !== 'function') return
  globalImeHooked = true
  document.addEventListener(
    'compositionstart',
    (event) => {
      if (isFormControl(event.target as Node | null)) globalComposing.add(event.target as Element)
    },
    true,
  )
  document.addEventListener(
    'compositionend',
    (event) => {
      if (isFormControl(event.target as Node | null)) globalComposing.delete(event.target as Element)
    },
    true,
  )
}

export function isSafeAttrName(name: string): boolean {
  if (!name || !SAFE_ATTR_NAME_RE.test(name)) return false
  const lower = name.toLowerCase()
  if (lower.startsWith('on') || lower === 'srcdoc') return false
  return true
}

export function isSafeUrl(url: string): boolean {
  let cleaned = ''
  for (let i = 0; i < url.length; i += 1) {
    const code = url.charCodeAt(i)
    if (code > 0x20 && code !== 0x7f) cleaned += url[i]
  }
  if (!cleaned || cleaned.startsWith('/') || cleaned.startsWith('#') || cleaned.startsWith('?') || cleaned.startsWith('./') || cleaned.startsWith('../')) return true
  const colon = cleaned.indexOf(':')
  if (colon === -1) return true
  const scheme = cleaned.slice(0, colon).toLowerCase()
  if (scheme === 'http' || scheme === 'https' || scheme === 'mailto' || scheme === 'tel' || scheme === 'blob') return true
  if (scheme === 'data') return SAFE_DATA_IMAGE_RE.test(cleaned)
  return false
}

export function checkTemplateId(id: number | string | null | undefined): number | string | null {
  if (id == null) return null
  if (typeof id === 'string') return id
  if (typeof id === 'number' && Number.isSafeInteger(id) && id >= 0 && id <= 0xffffffff) return id
  throw new RangeError('Invalid templateId (must be u32 or string): ' + String(id))
}

function isFormControl(node: Node | null | undefined): node is HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement {
  return Boolean(node && node.nodeType === ELEMENT_NODE && FORM_TAGS.has((node as Element).tagName))
}

function parseHtmlFragment(html: string): DocumentFragment {
  const tpl = document.createElement('template')
  tpl.innerHTML = html || ''
  return tpl.content
}

function atomicMoveNode(parent: Node, node: Node, before: Node | null) {
  const active = document.activeElement
  const hadFocus = Boolean(active && (node === active || (node instanceof Element && node.contains(active))))
  let selStart: number | null = null
  let selEnd: number | null = null
  if (hadFocus && active && 'selectionStart' in active) {
    try {
      selStart = (active as HTMLInputElement).selectionStart
      selEnd = (active as HTMLInputElement).selectionEnd
    } catch {
      // input types like email/number may throw on selectionStart
    }
  }
  const maybeMoveBefore = (parent as Element & { moveBefore?: (n: Node, ref: Node | null) => void }).moveBefore
  const doMove = () => {
    if (node.nodeType === ELEMENT_NODE && typeof maybeMoveBefore === 'function') {
      try {
        maybeMoveBefore.call(parent, node, before)
      } catch {
        parent.insertBefore(node, before)
      }
    } else {
      parent.insertBefore(node, before)
    }
  }
  const alpineMutate = typeof window !== 'undefined' ? window.Alpine?.mutateDom : undefined
  if (typeof alpineMutate === 'function') alpineMutate(doMove)
  else doMove()
  if (hadFocus && active && document.activeElement !== active && typeof (active as HTMLElement).focus === 'function') {
    ;(active as HTMLElement).focus({ preventScroll: true })
    if (selStart !== null && selEnd !== null && typeof (active as HTMLInputElement).setSelectionRange === 'function') {
      try {
        ;(active as HTMLInputElement).setSelectionRange(selStart, selEnd)
      } catch {
        // ignore non-selectable input types
      }
    }
  }
}

export interface HydrateManifest {
  version?: number
  templateId?: number | string | null
  root_template?: number | string | null
  slot_count?: number
  seq?: number
}

function listKeyToString(key: WireListKey): string {
  if ('Str' in key) return key.Str
  if ('UInt' in key) return String(key.UInt)
  return String(key.Int)
}

export type KxedViewPatchOp =
  | { op: 'SetText'; id: number | string; text: string }
  | { op: 'SetAttr'; id: number | string; name: string; value: string; force?: boolean }
  | { op: 'RemoveAttr'; id: number | string; name: string }
  | { op: 'SetBoolProp'; id: number | string; prop: string; value: boolean; force?: boolean }
  | { op: 'InsertBefore'; block: number | string; beforeKey?: string | null; key?: string; html: string }
  | { op: 'Remove'; block?: number | string; key?: string; id?: number | string }
  | { op: 'Move'; block: number | string; key: string; beforeKey?: string | null }
  | { op: 'ReplaceBlock'; block: number | string; html: string }
  | { op: 'FullSync'; html: string; seq?: number; templateId?: number | string }

export interface ViewPatcherOptions {
  templateId?: number | string | null
  initialSeq?: number
  reconnectBaseMs?: number
  onStateChange?: (state: 'open' | 'closed', seq: number) => void
  onPatch?: (seq: number) => void
  onSync?: (seq: number) => void
}

type KeyedEntry = { kind: 'el'; node: Element } | { kind: 'range'; start: Comment; end: Comment }

interface BlockAnchor {
  id: string
  start: Comment
  end: Comment
  keys: Map<string, KeyedEntry>
}

export class KxedViewPatcher {
  readonly refs = new Map<number | string, Node>()
  readonly blocks = new Map<string, BlockAnchor>()
  private readonly composing = new WeakSet<Element>()
  private _templateId: number | string | null
  private _seq: number
  private autoSlot = 0
  private ws: WebSocket | null = null
  private sse: EventSource | null = null
  private transportUrl: string | null = null
  private transportKind: 'ws' | 'sse' = 'ws'
  private closed = false
  private timer: ReturnType<typeof setTimeout> | null = null
  private attempt = 0
  private readonly onCompStart: EventListener
  private readonly onCompEnd: EventListener

  constructor(
    private readonly root: Element,
    private readonly opts: ViewPatcherOptions = {},
  ) {
    ensureGlobalImeTracking()
    const manifest = this.readManifest()
    this._templateId = checkTemplateId(opts.templateId ?? manifest?.templateId ?? manifest?.root_template ?? null)
    this._seq = opts.initialSeq ?? manifest?.seq ?? 0

    this.onCompStart = (event) => {
      if (isFormControl(event.target as Node | null)) this.composing.add(event.target as Element)
    }
    this.onCompEnd = (event) => {
      if (isFormControl(event.target as Node | null)) this.composing.delete(event.target as Element)
    }
    this.root.addEventListener('compositionstart', this.onCompStart, true)
    this.root.addEventListener('compositionend', this.onCompEnd, true)
    this.hydrate()
  }

  get lastAppliedSeq(): number {
    return this._seq
  }

  setSeq(seq: number) {
    this._seq = seq
  }

  get templateId(): number | string | null {
    return this._templateId
  }

  private readManifest(): HydrateManifest | null {
    const script = this.root.querySelector('script[type="application/json"][data-kx-hydrate]') || this.root.parentElement?.querySelector('script[type="application/json"][data-kx-hydrate]') || document.querySelector('script[type="application/json"][data-kx-hydrate]')
    if (!script?.textContent) return null
    try {
      return JSON.parse(script.textContent) as HydrateManifest
    } catch {
      return null
    }
  }

  private parseSlot(raw: string): number | string {
    if (!raw) return this.autoSlot++
    const n = Number(raw)
    const id: number | string = Number.isSafeInteger(n) && String(n) === raw ? n : raw
    if (typeof id === 'number' && id >= this.autoSlot) this.autoSlot = id + 1
    return id
  }

  private bindTextSlot(start: Comment, end: Comment, id: number | string) {
    const parent = start.parentNode
    if (!parent) return
    let cur: Node | null = start.nextSibling
    let textNode: Text | null = null
    while (cur && cur !== end) {
      const next: Node | null = cur.nextSibling
      if (cur.nodeType === TEXT_NODE) {
        if (!textNode) textNode = cur as Text
        else {
          textNode.data += (cur as Text).data
          parent.removeChild(cur)
        }
      }
      cur = next
    }
    if (!textNode) {
      textNode = document.createTextNode('')
      parent.insertBefore(textNode, end)
    }
    if (textNode.nodeType !== TEXT_NODE) throw new Error('C5 invariant violated for slot ' + String(id))
    this.refs.set(id, textNode)
  }

  private indexKeys(block: BlockAnchor, first: Node | null, stop: Node | null) {
    for (let cur = first; cur && cur !== stop; cur = cur.nextSibling) {
      if (cur.nodeType === ELEMENT_NODE) {
        const el = cur as Element
        const key = el.getAttribute('data-kx-key') ?? el.getAttribute('data-livecell-key')
        if (key !== null) block.keys.set(key, { kind: 'el', node: el })
      } else if (cur.nodeType === COMMENT_NODE && (cur as Comment).data.startsWith('kx:k:')) {
        const start = cur as Comment
        const key = start.data.slice(5)
        for (let scan = cur.nextSibling; scan && scan !== stop; scan = scan.nextSibling) {
          if (scan.nodeType === COMMENT_NODE && (scan as Comment).data === '/kx:k:' + key) {
            block.keys.set(key, { kind: 'range', start, end: scan as Comment })
            cur = scan
            break
          }
        }
      }
    }
  }

  private hydrateRange(first: Node | null, stop: Node | null) {
    const blockStack: Array<{ id: string; start: Comment }> = []
    const textStack: Array<{ id: number | string; start: Comment }> = []

    const walk = (node: Node | null, end: Node | null) => {
      for (let cur = node; cur && cur !== end;) {
        const next: Node | null = cur.nextSibling
        if (cur.nodeType === COMMENT_NODE) {
          const data = (cur as Comment).data
          if (data === 'kx:t' || data.startsWith('kx:t:')) {
            textStack.push({ start: cur as Comment, id: this.parseSlot(data.slice(5)) })
          } else if (data === '/kx:t' || data.startsWith('/kx:t:')) {
            const open = textStack.pop()
            if (open) this.bindTextSlot(open.start, cur as Comment, open.id)
          } else if (data.startsWith('kx:b:')) {
            blockStack.push({ id: data.slice(5), start: cur as Comment })
          } else if (data.startsWith('/kx:b:')) {
            const bid = data.slice(6)
            for (let i = blockStack.length - 1; i >= 0; i -= 1) {
              if (blockStack[i].id === bid) {
                const open = blockStack.splice(i, 1)[0]
                const blk: BlockAnchor = { id: bid, start: open.start, end: cur as Comment, keys: new Map() }
                this.indexKeys(blk, blk.start.nextSibling, blk.end)
                this.blocks.set(bid, blk)
                break
              }
            }
          }
        } else if (cur.nodeType === ELEMENT_NODE) {
          const el = cur as Element
          const sid = el.getAttribute('data-kx-s')
          if (sid !== null) this.refs.set(this.parseSlot(sid), el)
          if (el.firstChild) walk(el.firstChild, null)
        }
        cur = next
      }
    }
    walk(first, stop)
  }

  hydrate(): { refsCount: number; blocksCount: number } {
    this.refs.clear()
    this.blocks.clear()
    this.autoSlot = 0
    this.hydrateRange(this.root.firstChild, null)
    return { refsCount: this.refs.size, blocksCount: this.blocks.size }
  }

  private isProtected(el: Element, force?: boolean): boolean {
    if (force || !isFormControl(el)) return false
    return document.activeElement === el || this.composing.has(el) || globalComposing.has(el)
  }

  private itemNodes(entry: KeyedEntry): Node[] {
    if (entry.kind === 'el') return [entry.node]
    const out: Node[] = []
    for (let cur: Node | null = entry.start; cur; cur = cur.nextSibling) {
      out.push(cur)
      if (cur === entry.end) break
    }
    return out
  }

  private refNode(block: BlockAnchor, beforeKey?: string | null): Node | null {
    if (beforeKey == null) return block.end
    const target = block.keys.get(String(beforeKey))
    if (!target) return null
    return target.kind === 'el' ? target.node : target.start
  }

  private insertAndHydrate(block: BlockAnchor, html: string, before: Node) {
    const parent = block.end.parentNode
    if (!parent) return
    const frag = parseHtmlFragment(html)
    const first = frag.firstChild
    parent.insertBefore(frag, before)
    if (first) {
      this.hydrateRange(first, before)
      this.indexKeys(block, first, before)
    }
  }

  applyOp(op: KxedViewPatchOp): boolean {
    switch (op.op) {
      case 'SetText': {
        const node = this.refs.get(op.id)
        if (!node || node.nodeType !== TEXT_NODE) return false
        ;(node as Text).data = op.text == null ? '' : String(op.text)
        return true
      }
      case 'SetAttr': {
        const el = this.refs.get(op.id)
        if (!el || el.nodeType !== ELEMENT_NODE) return false
        if (!isSafeAttrName(op.name)) return false
        const val = op.value == null ? '' : String(op.value)
        if (URL_ATTRS.has(op.name.toLowerCase()) && !isSafeUrl(val)) return false
        if (op.name === 'value' && isFormControl(el)) {
          if (this.isProtected(el, op.force)) return true
          el.value = val
        }
        ;(el as Element).setAttribute(op.name, val)
        return true
      }
      case 'RemoveAttr': {
        const el = this.refs.get(op.id)
        if (!el || el.nodeType !== ELEMENT_NODE || !isSafeAttrName(op.name)) return false
        ;(el as Element).removeAttribute(op.name)
        return true
      }
      case 'SetBoolProp': {
        const el = this.refs.get(op.id)
        if (!el || el.nodeType !== ELEMENT_NODE) return false
        if ((op.prop === 'checked' || op.prop === 'selected') && this.isProtected(el as Element, op.force)) return true
        ;(el as unknown as Record<string, unknown>)[op.prop] = Boolean(op.value)
        return true
      }
      case 'InsertBefore': {
        const block = this.blocks.get(String(op.block))
        const ref = block ? this.refNode(block, op.beforeKey) : null
        if (!block || !ref || !block.end.parentNode) return false
        this.insertAndHydrate(block, op.html, ref)
        return true
      }
      case 'Remove': {
        if (op.block != null && op.key != null) {
          const block = this.blocks.get(String(op.block))
          const entry = block?.keys.get(String(op.key))
          if (!block || !entry) return false
          for (const node of this.itemNodes(entry)) node.parentNode?.removeChild(node)
          block.keys.delete(String(op.key))
          return true
        }
        if (op.id == null) return false
        const node = this.refs.get(op.id)
        if (!node || !node.parentNode) return false
        node.parentNode.removeChild(node)
        this.refs.delete(op.id)
        return true
      }
      case 'Move': {
        const block = this.blocks.get(String(op.block))
        const entry = block?.keys.get(String(op.key))
        const ref = block ? this.refNode(block, op.beforeKey) : null
        if (!block || !entry || !ref || !block.end.parentNode) return false
        const parent = block.end.parentNode
        for (const node of this.itemNodes(entry)) atomicMoveNode(parent, node, ref)
        return true
      }
      case 'ReplaceBlock': {
        const block = this.blocks.get(String(op.block))
        if (!block || !block.start.parentNode) return false
        const parent = block.start.parentNode
        for (let cur = block.start.nextSibling; cur && cur !== block.end;) {
          const next = cur.nextSibling
          parent.removeChild(cur)
          cur = next
        }
        block.keys.clear()
        this.insertAndHydrate(block, op.html, block.end)
        return true
      }
      case 'FullSync': {
        if (op.templateId != null) this._templateId = checkTemplateId(op.templateId)
        this.root.innerHTML = op.html || ''
        this.hydrate()
        if (op.seq != null) this._seq = op.seq
        return true
      }
      default:
        return false
    }
  }

  applyBatch(ops: KxedViewPatchOp[], seq?: number): { ok: true; seq: number } | { ok: false; reason: string } {
    if (seq != null && seq !== this._seq + 1) return { ok: false, reason: 'seq_mismatch' }
    for (let i = 0; i < ops.length; i += 1) {
      if (!this.applyOp(ops[i])) return { ok: false, reason: 'op_failed' }
    }
    if (seq != null) this._seq = seq
    return { ok: true, seq: this._seq }
  }

  private applyFullSyncHtml(html: string, nextSeq: number): boolean {
    const frag = parseHtmlFragment(html)
    const firstEl = frag.firstElementChild
    const sameWrapper = firstEl !== null && frag.childElementCount === 1 && ((this.root.id && firstEl.id === this.root.id) || (this.root.hasAttribute('data-livecell-id') && firstEl.getAttribute('data-livecell-id') === this.root.getAttribute('data-livecell-id')))
    if (sameWrapper) {
      patchDomTree(this.root, html)
    } else {
      this.root.innerHTML = html || ''
    }
    this.hydrate()
    this._seq = nextSeq
    return true
  }

  private applyKeyedWireOp(slot: number, op: WireKeyedPatchOp): boolean {
    if ('Remove' in op) {
      return this.applyOp({ op: 'Remove', block: slot, key: listKeyToString(op.Remove.key) })
    }
    if ('InsertBefore' in op) {
      return this.applyOp({
        op: 'InsertBefore',
        block: slot,
        beforeKey: op.InsertBefore.before_key ? listKeyToString(op.InsertBefore.before_key) : null,
        key: listKeyToString(op.InsertBefore.key),
        html: op.InsertBefore.html,
      })
    }
    if ('MoveBefore' in op) {
      return this.applyOp({
        op: 'Move',
        block: slot,
        key: listKeyToString(op.MoveBefore.key),
        beforeKey: op.MoveBefore.before_key ? listKeyToString(op.MoveBefore.before_key) : null,
      })
    }
    if ('Replace' in op) {
      const block = this.blocks.get(String(slot))
      const key = listKeyToString(op.Replace.key)
      const entry = block?.keys.get(key)
      if (!block || !entry) return false
      const nodes = this.itemNodes(entry)
      const anchor = nodes[0]
      const parent = anchor?.parentNode
      if (!parent) return false
      this.insertAndHydrate(block, op.Replace.html, anchor)
      for (const node of nodes) node.parentNode?.removeChild(node)
      return true
    }
    const block = this.blocks.get(String(slot))
    const key = listKeyToString(op.Patch.key)
    const entry = block?.keys.get(key)
    if (!block || !entry) return false
    if (entry.kind === 'el') {
      const childPatcher = new KxedViewPatcher(entry.node, { initialSeq: this._seq })
      try {
        for (const subOp of op.Patch.ops) {
          if (!childPatcher.applyWireOp(subOp)) return false
        }
        return true
      } finally {
        childPatcher.destroy()
      }
    }
    for (const subOp of op.Patch.ops) {
      if (!this.applyWireOp(subOp)) return false
    }
    return true
  }

  applyWireOp(op: WirePatchOp): boolean {
    if ('SetText' in op) {
      return this.applyOp({ op: 'SetText', id: op.SetText.slot, text: op.SetText.text })
    }
    if ('SetAttr' in op) {
      return this.applyOp({
        op: 'SetAttr',
        id: op.SetAttr.slot,
        name: op.SetAttr.name,
        value: op.SetAttr.value,
        force: op.SetAttr.force,
      })
    }
    if ('RemoveAttr' in op) {
      return this.applyOp({ op: 'RemoveAttr', id: op.RemoveAttr.slot, name: op.RemoveAttr.name })
    }
    if ('SetBoolProp' in op) {
      return this.applyOp({
        op: 'SetBoolProp',
        id: op.SetBoolProp.slot,
        prop: op.SetBoolProp.name,
        value: op.SetBoolProp.enabled,
      })
    }
    if ('ReplaceBlock' in op) {
      return this.applyOp({ op: 'ReplaceBlock', block: op.ReplaceBlock.slot, html: op.ReplaceBlock.html })
    }
    if ('PatchChild' in op) {
      for (const subOp of op.PatchChild.ops) {
        if (!this.applyWireOp(subOp)) return false
      }
      return true
    }
    if ('KeyedList' in op) {
      for (const keyedOp of op.KeyedList.ops) {
        if (!this.applyKeyedWireOp(op.KeyedList.slot, keyedOp)) return false
      }
      return true
    }
    if ('FullSync' in op) {
      return this.applyFullSyncHtml(op.FullSync.html, this._seq)
    }
    return false
  }

  applyFrame(frame: WirePatchFrame): { ok: true; seq: number } | { ok: false; reason: string } {
    const fullSync = frame.ops.find((op): op is { FullSync: { html: string } } => 'FullSync' in op)
    if (fullSync) {
      this.applyFullSyncHtml(fullSync.FullSync.html, frame.next_seq)
      this.opts.onSync?.(this._seq)
      return { ok: true, seq: this._seq }
    }
    if (frame.base_seq !== this._seq) return { ok: false, reason: 'seq_mismatch' }
    for (let i = 0; i < frame.ops.length; i += 1) {
      if (!this.applyWireOp(frame.ops[i])) return { ok: false, reason: 'op_failed' }
    }
    this._seq = frame.next_seq
    this.opts.onPatch?.(this._seq)
    return { ok: true, seq: this._seq }
  }

  handleMessage(raw: string | Record<string, unknown>) {
    const msg = typeof raw === 'string' ? (JSON.parse(raw) as Record<string, unknown>) : raw
    if (msg.templateId != null) checkTemplateId(msg.templateId as number | string)
    if (msg.type === 'full_sync') {
      this.applyOp({
        op: 'FullSync',
        html: String(msg.html || ''),
        seq: typeof msg.seq === 'number' ? msg.seq : undefined,
        templateId: msg.templateId as number | string | undefined,
      })
      this.opts.onSync?.(this._seq)
    } else if (msg.type === 'patch') {
      const res = this.applyBatch((msg.ops as KxedViewPatchOp[]) || [], typeof msg.seq === 'number' ? msg.seq : undefined)
      if (!res.ok) this.send({ type: 'resync', last_applied_seq: this._seq, templateId: this._templateId })
      else this.opts.onPatch?.(res.seq)
    }
  }

  connect(url: string, transport: 'ws' | 'sse' = 'ws') {
    this.transportUrl = url
    this.transportKind = transport
    this.closed = false
    const fullUrl = url + (url.includes('?') ? '&' : '?') + 'last_applied_seq=' + encodeURIComponent(String(this._seq))
    if (transport === 'sse') {
      const sse = new EventSource(fullUrl)
      this.sse = sse
      sse.onopen = () => {
        this.attempt = 0
        this.opts.onStateChange?.('open', this._seq)
      }
      sse.onmessage = (event) => this.handleMessage(event.data)
      sse.addEventListener('patch', (event) => this.handleMessage((event as MessageEvent).data))
      sse.addEventListener('full_sync', (event) => this.handleMessage((event as MessageEvent).data))
      sse.onerror = () => {
        this.opts.onStateChange?.('closed', this._seq)
        sse.close()
        this.scheduleReconnect()
      }
      return
    }
    const ws = new WebSocket(fullUrl)
    this.ws = ws
    ws.onopen = () => {
      this.attempt = 0
      this.opts.onStateChange?.('open', this._seq)
    }
    ws.onmessage = (event) => this.handleMessage(event.data)
    ws.onclose = () => {
      this.opts.onStateChange?.('closed', this._seq)
      this.scheduleReconnect()
    }
  }

  private scheduleReconnect() {
    if (this.closed || !this.transportUrl) return
    const delay = Math.min(5000, (this.opts.reconnectBaseMs || 100) * 2 ** this.attempt++)
    this.timer = setTimeout(() => {
      if (this.transportUrl) this.connect(this.transportUrl, this.transportKind)
    }, delay)
  }

  send(payload: string | Record<string, unknown>) {
    if (this.ws && this.ws.readyState === 1) {
      this.ws.send(typeof payload === 'string' ? payload : JSON.stringify(payload))
    }
  }

  disconnect() {
    this.closed = true
    if (this.timer) clearTimeout(this.timer)
    this.timer = null
    this.ws?.close()
    this.ws = null
    this.sse?.close()
    this.sse = null
  }

  destroy() {
    this.disconnect()
    this.root.removeEventListener('compositionstart', this.onCompStart, true)
    this.root.removeEventListener('compositionend', this.onCompEnd, true)
    this.refs.clear()
    this.blocks.clear()
  }
}

export function createViewPatcher(root: Element, options?: ViewPatcherOptions): KxedViewPatcher {
  return new KxedViewPatcher(root, options)
}

export interface DomPatchOptions {
  key?: (element: Element) => string | null
  updating?: (from: Node, to: Node, skip: () => void, skipChildren: () => void) => void
  added?: (node: Node) => void
}

function defaultElementKey(el: Element): string | null {
  return el.getAttribute('data-kx-key') || el.getAttribute('data-livecell-key') || el.getAttribute('data-livecell-id') || el.id || null
}

function isProtectedLiveControl(el: Element): boolean {
  if (!isFormControl(el)) return false
  return document.activeElement === el || globalComposing.has(el)
}

function collectAlpineManagedAttrs(el: Element): Set<string> | null {
  let managed: Set<string> | null = null
  for (const name of el.getAttributeNames()) {
    let target: string | null = null
    if (name === 'x-show') target = 'style'
    else if (name.startsWith('x-bind:')) target = name.slice(7).split('.')[0]
    else if (name.startsWith(':') && name.length > 1) target = name.slice(1).split('.')[0]
    if (target) {
      if (!managed) managed = new Set()
      managed.add(target)
    }
  }
  return managed
}

function syncAttributes(from: Element, to: Element) {
  const toNames = new Set(to.getAttributeNames())
  const alpineManaged = collectAlpineManagedAttrs(from)
  for (const name of from.getAttributeNames()) {
    if (!toNames.has(name) && !(alpineManaged && alpineManaged.has(name))) from.removeAttribute(name)
  }
  const formProtected = isProtectedLiveControl(from)
  for (const name of toNames) {
    if (!isSafeAttrName(name)) continue
    if (alpineManaged && alpineManaged.has(name)) continue
    const nextVal = to.getAttribute(name) ?? ''
    if (URL_ATTRS.has(name.toLowerCase()) && !isSafeUrl(nextVal)) continue
    if (name === 'value' && isFormControl(from)) {
      if (formProtected) continue
      if (from.value !== nextVal) from.value = nextVal
    }
    if (from.getAttribute(name) !== nextVal) from.setAttribute(name, nextVal)
  }
  if (from.tagName === 'INPUT' && !formProtected) {
    const input = from as HTMLInputElement
    if (input.type === 'checkbox' || input.type === 'radio') {
      const checked = to.hasAttribute('checked')
      if (input.checked !== checked) input.checked = checked
    } else if (!to.hasAttribute('value') && input.value !== '') {
      input.value = ''
    }
  } else if (from.tagName === 'OPTION' && !formProtected) {
    const opt = from as HTMLOptionElement
    const selected = to.hasAttribute('selected')
    if (opt.selected !== selected) opt.selected = selected
  }
}

function patchElement(from: Element, to: Element, opts: DomPatchOptions): Element {
  const keyFn = opts.key || defaultElementKey
  const fromKey = keyFn(from)
  const toKey = keyFn(to)
  if (from.tagName !== to.tagName || fromKey !== toKey) {
    from.replaceWith(to)
    opts.added?.(to)
    return to
  }
  let skipped = false
  let skippedChildren = false
  opts.updating?.(
    from,
    to,
    () => {
      skipped = true
    },
    () => {
      skippedChildren = true
    },
  )
  if (skipped) return from
  syncAttributes(from, to)
  if (!skippedChildren && !from.hasAttribute('x-text') && !from.hasAttribute('x-html')) patchChildren(from, to, opts)
  return from
}

function patchChildren(fromParent: Element, toParent: Element, opts: DomPatchOptions) {
  const keyFn = opts.key || defaultElementKey
  const keyedExisting = new Map<string, Element>()
  for (let child = fromParent.firstChild; child; child = child.nextSibling) {
    if (child.nodeType === ELEMENT_NODE) {
      const k = keyFn(child as Element)
      if (k !== null && !keyedExisting.has(k)) keyedExisting.set(k, child as Element)
    }
  }

  let cursor: Node | null = fromParent.firstChild
  const toNodes = Array.from(toParent.childNodes)

  for (const toChild of toNodes) {
    if (toChild.nodeType === ELEMENT_NODE) {
      const toEl = toChild as Element
      const k = keyFn(toEl)
      if (k !== null) {
        const match = keyedExisting.get(k)
        if (match) {
          keyedExisting.delete(k)
          if (match === cursor) {
            cursor = cursor.nextSibling
          } else {
            atomicMoveNode(fromParent, match, cursor)
          }
          patchElement(match, toEl, opts)
          continue
        }
        fromParent.insertBefore(toEl, cursor)
        opts.added?.(toEl)
        continue
      }

      // Unkeyed element: try matching current cursor or look ahead for an unkeyed same-tag sibling
      let match: Element | null = null
      if (cursor && cursor.nodeType === ELEMENT_NODE && (cursor as Element).tagName === toEl.tagName && keyFn(cursor as Element) === null) {
        match = cursor as Element
        cursor = cursor.nextSibling
      } else {
        for (let scan = cursor?.nextSibling || null; scan; scan = scan.nextSibling) {
          if (scan.nodeType === ELEMENT_NODE && (scan as Element).tagName === toEl.tagName && keyFn(scan as Element) === null) {
            match = scan as Element
            atomicMoveNode(fromParent, match, cursor)
            break
          }
        }
      }
      if (match) {
        patchElement(match, toEl, opts)
      } else {
        fromParent.insertBefore(toEl, cursor)
        opts.added?.(toEl)
      }
    } else if (toChild.nodeType === TEXT_NODE || toChild.nodeType === COMMENT_NODE) {
      if (cursor && cursor.nodeType === toChild.nodeType) {
        const nextVal = (toChild as CharacterData).data
        if ((cursor as CharacterData).data !== nextVal) (cursor as CharacterData).data = nextVal
        cursor = cursor.nextSibling
      } else {
        fromParent.insertBefore(toChild, cursor)
      }
    }
  }

  while (cursor) {
    const next = cursor.nextSibling
    fromParent.removeChild(cursor)
    cursor = next
  }
}

export function patchDomTree(from: Element, html: string, options: DomPatchOptions = {}): Element {
  ensureGlobalImeTracking()
  const frag = parseHtmlFragment(html)
  const to = frag.firstElementChild
  if (!to) return from
  return patchElement(from, to, options)
}
