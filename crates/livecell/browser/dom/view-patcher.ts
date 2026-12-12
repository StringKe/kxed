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

interface SlotScope {
  refs: Map<number | string, Node>
  blocks: Map<string, BlockAnchor>
  autoSlot: number
}

function createSlotScope(): SlotScope {
  return {
    refs: new Map<number | string, Node>(),
    blocks: new Map<string, BlockAnchor>(),
    autoSlot: 0,
  }
}

type KeyedEntry = { kind: 'el'; key: string; node: Element; scope: SlotScope } | { kind: 'range'; key: string; start: Comment; end: Comment; scope: SlotScope }

interface BlockAnchor {
  id: string
  start: Comment
  end: Comment
  scope: SlotScope
  keys: Map<string, KeyedEntry>
}

function findMatchingComment(start: Comment, openData: string, closeData: string, stop: Node | null): Comment | null {
  let depth = 1
  for (let cur = start.nextSibling; cur && cur !== stop; cur = cur.nextSibling) {
    if (cur.nodeType === COMMENT_NODE) {
      const data = (cur as Comment).data
      if (data === openData) depth += 1
      else if (data === closeData) {
        depth -= 1
        if (depth === 0) return cur as Comment
      }
    }
  }
  return null
}

function findMatchingTextEnd(start: Comment, rawId: string, stop: Node | null): Comment | null {
  let depth = 1
  const explicitClose = rawId ? '/kx:t:' + rawId : '/kx:t'
  for (let cur = start.nextSibling; cur && cur !== stop; cur = cur.nextSibling) {
    if (cur.nodeType === COMMENT_NODE) {
      const data = (cur as Comment).data
      if (data === 'kx:t' || data.startsWith('kx:t:')) {
        depth += 1
      } else if (data === '/kx:t' || data.startsWith('/kx:t:')) {
        depth -= 1
        if (depth === 0) {
          if (!rawId || data === explicitClose || data === '/kx:t') return cur as Comment
          return null
        }
      }
    }
  }
  return null
}

export class KxedViewPatcher {
  private readonly rootScope: SlotScope = createSlotScope()
  readonly refs: Map<number | string, Node> = this.rootScope.refs
  readonly blocks: Map<string, BlockAnchor> = this.rootScope.blocks
  private readonly composing = new WeakSet<Element>()
  private _templateId: number | string | null
  private _seq: number
  private desynced = false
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

  private parseSlot(scope: SlotScope, raw: string): number | string {
    if (!raw) return scope.autoSlot++
    const n = Number(raw)
    const id: number | string = Number.isSafeInteger(n) && String(n) === raw ? n : raw
    if (typeof id === 'number' && id >= scope.autoSlot) scope.autoSlot = id + 1
    return id
  }

  private bindElementSlots(scope: SlotScope, el: Element) {
    const sid = el.getAttribute('data-kx-s')
    if (sid === null) return
    const trimmed = sid.trim()
    if (!trimmed) {
      scope.refs.set(this.parseSlot(scope, ''), el)
      return
    }
    for (const part of trimmed.split(/[\s,]+/)) {
      if (part) scope.refs.set(this.parseSlot(scope, part), el)
    }
  }

  private bindTextSlot(scope: SlotScope, start: Comment, end: Comment, id: number | string) {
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
    scope.refs.set(id, textNode)
  }

  private hydrateBlockContent(block: BlockAnchor) {
    block.keys.clear()
    block.scope = createSlotScope()
    let hasKeyed = false
    for (let cur: Node | null = block.start.nextSibling; cur && cur !== block.end;) {
      if (cur.nodeType === COMMENT_NODE && (cur as Comment).data.startsWith('kx:k:')) {
        const start = cur as Comment
        const key = start.data.slice(5)
        const end = findMatchingComment(start, 'kx:k:' + key, '/kx:k:' + key, block.end)
        if (!end) {
          cur = start.nextSibling
          continue
        }
        hasKeyed = true
        const entryScope = createSlotScope()
        this.hydrateScope(entryScope, start.nextSibling, end)
        block.keys.set(key, { kind: 'range', key, start, end, scope: entryScope })
        cur = end.nextSibling
        continue
      }
      if (cur.nodeType === ELEMENT_NODE) {
        const el = cur as Element
        const key = el.getAttribute('data-kx-key') ?? el.getAttribute('data-livecell-key')
        if (key !== null) {
          hasKeyed = true
          const entryScope = createSlotScope()
          this.bindElementSlots(entryScope, el)
          if (el.firstChild) this.hydrateScope(entryScope, el.firstChild, null)
          block.keys.set(key, { kind: 'el', key, node: el, scope: entryScope })
          cur = cur.nextSibling
          continue
        }
      }
      cur = cur.nextSibling
    }
    if (!hasKeyed) {
      this.hydrateScope(block.scope, block.start.nextSibling, block.end)
    }
  }

  private hydrateScope(scope: SlotScope, first: Node | null, stop: Node | null) {
    for (let cur = first; cur && cur !== stop;) {
      const next: Node | null = cur.nextSibling
      if (cur.nodeType === COMMENT_NODE) {
        const data = (cur as Comment).data
        if (data === 'kx:t' || data.startsWith('kx:t:')) {
          const rawId = data.length > 4 ? data.slice(5) : ''
          const end = findMatchingTextEnd(cur as Comment, rawId, stop)
          if (end) {
            const id = this.parseSlot(scope, rawId)
            this.bindTextSlot(scope, cur as Comment, end, id)
            cur = end.nextSibling
            continue
          }
        } else if (data.startsWith('kx:b:')) {
          const bid = data.slice(5)
          const numericBid = Number(bid)
          if (Number.isSafeInteger(numericBid) && String(numericBid) === bid && numericBid >= scope.autoSlot) {
            scope.autoSlot = numericBid + 1
          }
          const end = findMatchingComment(cur as Comment, 'kx:b:' + bid, '/kx:b:' + bid, stop)
          if (end) {
            const blk: BlockAnchor = {
              id: bid,
              start: cur as Comment,
              end,
              scope: createSlotScope(),
              keys: new Map(),
            }
            this.hydrateBlockContent(blk)
            scope.blocks.set(bid, blk)
            cur = end.nextSibling
            continue
          }
        }
      } else if (cur.nodeType === ELEMENT_NODE) {
        const el = cur as Element
        this.bindElementSlots(scope, el)
        if (el.firstChild) this.hydrateScope(scope, el.firstChild, null)
      }
      cur = next
    }
  }

  hydrate(): { refsCount: number; blocksCount: number } {
    this.rootScope.refs.clear()
    this.rootScope.blocks.clear()
    this.rootScope.autoSlot = 0
    this.desynced = false
    this.hydrateScope(this.rootScope, this.root.firstChild, null)
    return { refsCount: this.rootScope.refs.size, blocksCount: this.rootScope.blocks.size }
  }

  private isProtected(el: Element, force?: boolean): boolean {
    if (force || !isFormControl(el)) return false
    return document.activeElement === el || this.composing.has(el) || globalComposing.has(el)
  }

  private isLiveNode(node: Node | null | undefined): node is Node {
    return Boolean(node && this.root.contains(node))
  }

  private isLiveBlock(block: BlockAnchor | undefined): block is BlockAnchor {
    return Boolean(block && block.start.parentNode && block.start.parentNode === block.end.parentNode && this.root.contains(block.start))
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

  private insertKeyedItem(block: BlockAnchor, key: string, html: string, before: Node): KeyedEntry | null {
    const parent = block.end.parentNode
    if (!parent) return null
    const frag = parseHtmlFragment(html)
    const first = frag.firstChild
    const last = frag.lastChild
    if (first && last && first !== last && first.nodeType === COMMENT_NODE && last.nodeType === COMMENT_NODE && (first as Comment).data === 'kx:k:' + key && (last as Comment).data === '/kx:k:' + key) {
      const start = first as Comment
      const end = last as Comment
      parent.insertBefore(frag, before)
      const entryScope = createSlotScope()
      this.hydrateScope(entryScope, start.nextSibling, end)
      return { kind: 'range', key, start, end, scope: entryScope }
    }
    if (frag.childNodes.length === 1 && first && first.nodeType === ELEMENT_NODE) {
      const el = first as Element
      const attrKey = el.getAttribute('data-kx-key') ?? el.getAttribute('data-livecell-key')
      if (attrKey === key) {
        parent.insertBefore(frag, before)
        const entryScope = createSlotScope()
        this.bindElementSlots(entryScope, el)
        if (el.firstChild) this.hydrateScope(entryScope, el.firstChild, null)
        return { kind: 'el', key, node: el, scope: entryScope }
      }
    }
    const start = document.createComment('kx:k:' + key)
    const end = document.createComment('/kx:k:' + key)
    parent.insertBefore(start, before)
    parent.insertBefore(frag, before)
    parent.insertBefore(end, before)
    const entryScope = createSlotScope()
    this.hydrateScope(entryScope, start.nextSibling, end)
    return { kind: 'range', key, start, end, scope: entryScope }
  }

  private findUniqueNestedRef(scope: SlotScope, id: number | string): Node | null {
    let found: Node | null = null
    let ambiguous = false
    const visit = (current: SlotScope) => {
      if (ambiguous) return
      for (const block of current.blocks.values()) {
        if (block.scope.refs.has(id)) {
          if (found) {
            ambiguous = true
            return
          }
          found = block.scope.refs.get(id) ?? null
        }
        visit(block.scope)
        for (const entry of block.keys.values()) {
          if (entry.scope.refs.has(id)) {
            if (found) {
              ambiguous = true
              return
            }
            found = entry.scope.refs.get(id) ?? null
          }
          visit(entry.scope)
        }
      }
    }
    visit(scope)
    return ambiguous ? null : found
  }

  private applyOpInScope(scope: SlotScope, op: KxedViewPatchOp, allowNestedFallback = false): boolean {
    switch (op.op) {
      case 'SetText': {
        const node = scope.refs.get(op.id) ?? (allowNestedFallback ? this.findUniqueNestedRef(scope, op.id) : null)
        if (!this.isLiveNode(node) || node.nodeType !== TEXT_NODE) return false
        ;(node as Text).data = op.text == null ? '' : String(op.text)
        return true
      }
      case 'SetAttr': {
        const el = scope.refs.get(op.id) ?? (allowNestedFallback ? this.findUniqueNestedRef(scope, op.id) : null)
        if (!this.isLiveNode(el) || el.nodeType !== ELEMENT_NODE) return false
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
        const el = scope.refs.get(op.id) ?? (allowNestedFallback ? this.findUniqueNestedRef(scope, op.id) : null)
        if (!this.isLiveNode(el) || el.nodeType !== ELEMENT_NODE || !isSafeAttrName(op.name)) return false
        ;(el as Element).removeAttribute(op.name)
        return true
      }
      case 'SetBoolProp': {
        const el = scope.refs.get(op.id) ?? (allowNestedFallback ? this.findUniqueNestedRef(scope, op.id) : null)
        if (!this.isLiveNode(el) || el.nodeType !== ELEMENT_NODE) return false
        if (!isSafeAttrName(op.prop) || op.prop === '__proto__' || op.prop === 'constructor' || op.prop === 'prototype' || op.prop === 'innerHTML' || op.prop === 'outerHTML') return false
        if ((op.prop === 'checked' || op.prop === 'selected') && this.isProtected(el as Element, op.force)) return true
        ;(el as unknown as Record<string, unknown>)[op.prop] = Boolean(op.value)
        return true
      }
      case 'InsertBefore': {
        const block = scope.blocks.get(String(op.block))
        if (!this.isLiveBlock(block)) return false
        const ref = this.refNode(block, op.beforeKey)
        if (!ref) return false
        if (op.key != null) {
          const key = String(op.key)
          if (block.keys.has(key)) return false
          const entry = this.insertKeyedItem(block, key, op.html, ref)
          if (!entry) return false
          block.keys.set(key, entry)
          return true
        }
        const parent = block.end.parentNode
        if (!parent) return false
        const frag = parseHtmlFragment(op.html)
        parent.insertBefore(frag, ref)
        this.hydrateBlockContent(block)
        return true
      }
      case 'Remove': {
        if (op.block != null && op.key != null) {
          const block = scope.blocks.get(String(op.block))
          if (!this.isLiveBlock(block)) return false
          const key = String(op.key)
          const entry = block.keys.get(key)
          if (!entry) return false
          for (const node of this.itemNodes(entry)) node.parentNode?.removeChild(node)
          block.keys.delete(key)
          return true
        }
        if (op.id == null) return false
        const node = scope.refs.get(op.id)
        if (!this.isLiveNode(node) || !node.parentNode) return false
        node.parentNode.removeChild(node)
        scope.refs.delete(op.id)
        return true
      }
      case 'Move': {
        const block = scope.blocks.get(String(op.block))
        if (!this.isLiveBlock(block)) return false
        const key = String(op.key)
        const entry = block.keys.get(key)
        const ref = this.refNode(block, op.beforeKey)
        if (!entry || !ref) return false
        if (op.beforeKey != null && String(op.beforeKey) === key) return true
        const parent = block.end.parentNode!
        for (const node of this.itemNodes(entry)) atomicMoveNode(parent, node, ref)
        return true
      }
      case 'ReplaceBlock': {
        const block = scope.blocks.get(String(op.block))
        if (!this.isLiveBlock(block)) return false
        const parent = block.start.parentNode!
        for (let cur = block.start.nextSibling; cur && cur !== block.end;) {
          const next = cur.nextSibling
          parent.removeChild(cur)
          cur = next
        }
        const frag = parseHtmlFragment(op.html)
        parent.insertBefore(frag, block.end)
        this.hydrateBlockContent(block)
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

  applyOp(op: KxedViewPatchOp): boolean {
    return this.applyOpInScope(this.rootScope, op, true)
  }

  applyBatch(ops: KxedViewPatchOp[], seq?: number): { ok: true; seq: number } | { ok: false; reason: string } {
    const hasFullSync = ops.some((op) => op.op === 'FullSync')
    if (this.desynced && !hasFullSync) return { ok: false, reason: 'desynced' }
    if (!hasFullSync && seq != null && seq !== this._seq + 1) return { ok: false, reason: 'seq_mismatch' }
    for (let i = 0; i < ops.length; i += 1) {
      if (!this.applyOp(ops[i])) {
        if (i > 0) this.desynced = true
        return { ok: false, reason: 'op_failed' }
      }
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

  private applyKeyedWireOp(scope: SlotScope, slot: number, op: WireKeyedPatchOp): boolean {
    if ('Remove' in op) {
      return this.applyOpInScope(scope, { op: 'Remove', block: slot, key: listKeyToString(op.Remove.key) })
    }
    if ('InsertBefore' in op) {
      return this.applyOpInScope(scope, {
        op: 'InsertBefore',
        block: slot,
        beforeKey: op.InsertBefore.before_key ? listKeyToString(op.InsertBefore.before_key) : null,
        key: listKeyToString(op.InsertBefore.key),
        html: op.InsertBefore.html,
      })
    }
    if ('MoveBefore' in op) {
      return this.applyOpInScope(scope, {
        op: 'Move',
        block: slot,
        key: listKeyToString(op.MoveBefore.key),
        beforeKey: op.MoveBefore.before_key ? listKeyToString(op.MoveBefore.before_key) : null,
      })
    }
    if ('Replace' in op) {
      const block = scope.blocks.get(String(slot))
      if (!this.isLiveBlock(block)) return false
      const key = listKeyToString(op.Replace.key)
      const entry = block.keys.get(key)
      if (!entry) return false
      const nodes = this.itemNodes(entry)
      const anchor = nodes[0]
      if (!anchor?.parentNode) return false
      const newEntry = this.insertKeyedItem(block, key, op.Replace.html, anchor)
      if (!newEntry) return false
      for (const node of nodes) node.parentNode?.removeChild(node)
      block.keys.set(key, newEntry)
      return true
    }
    const block = scope.blocks.get(String(slot))
    if (!this.isLiveBlock(block)) return false
    const key = listKeyToString(op.Patch.key)
    const entry = block.keys.get(key)
    if (!entry) return false
    for (const subOp of op.Patch.ops) {
      if (!this.applyWireOpInScope(entry.scope, subOp)) return false
    }
    return true
  }

  private applyWireOpInScope(scope: SlotScope, op: WirePatchOp): boolean {
    if ('SetText' in op) {
      return this.applyOpInScope(scope, { op: 'SetText', id: op.SetText.slot, text: op.SetText.text })
    }
    if ('SetAttr' in op) {
      return this.applyOpInScope(scope, {
        op: 'SetAttr',
        id: op.SetAttr.slot,
        name: op.SetAttr.name,
        value: op.SetAttr.value,
        force: op.SetAttr.force,
      })
    }
    if ('RemoveAttr' in op) {
      return this.applyOpInScope(scope, { op: 'RemoveAttr', id: op.RemoveAttr.slot, name: op.RemoveAttr.name })
    }
    if ('SetBoolProp' in op) {
      return this.applyOpInScope(scope, {
        op: 'SetBoolProp',
        id: op.SetBoolProp.slot,
        prop: op.SetBoolProp.name,
        value: op.SetBoolProp.enabled,
      })
    }
    if ('ReplaceBlock' in op) {
      return this.applyOpInScope(scope, { op: 'ReplaceBlock', block: op.ReplaceBlock.slot, html: op.ReplaceBlock.html })
    }
    if ('PatchChild' in op) {
      const block = scope.blocks.get(String(op.PatchChild.slot))
      if (!this.isLiveBlock(block)) return false
      for (const subOp of op.PatchChild.ops) {
        if (!this.applyWireOpInScope(block.scope, subOp)) return false
      }
      return true
    }
    if ('KeyedList' in op) {
      const block = scope.blocks.get(String(op.KeyedList.slot))
      if (!this.isLiveBlock(block)) return false
      for (const keyedOp of op.KeyedList.ops) {
        if (!this.applyKeyedWireOp(scope, op.KeyedList.slot, keyedOp)) return false
      }
      return true
    }
    if ('FullSync' in op) {
      return this.applyFullSyncHtml(op.FullSync.html, this._seq)
    }
    return false
  }

  applyWireOp(op: WirePatchOp): boolean {
    return this.applyWireOpInScope(this.rootScope, op)
  }

  applyFrame(frame: WirePatchFrame): { ok: true; seq: number } | { ok: false; reason: string } {
    const fullSync = frame.ops.find((op): op is { FullSync: { html: string } } => 'FullSync' in op)
    if (fullSync) {
      this.applyFullSyncHtml(fullSync.FullSync.html, frame.next_seq)
      this.opts.onSync?.(this._seq)
      return { ok: true, seq: this._seq }
    }
    if (this.desynced) return { ok: false, reason: 'desynced' }
    if (frame.base_seq !== this._seq) return { ok: false, reason: 'seq_mismatch' }
    for (let i = 0; i < frame.ops.length; i += 1) {
      if (!this.applyWireOpInScope(this.rootScope, frame.ops[i])) {
        if (i > 0) this.desynced = true
        return { ok: false, reason: 'op_failed' }
      }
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
