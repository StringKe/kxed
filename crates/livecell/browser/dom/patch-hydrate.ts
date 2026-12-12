import { COMMENT_NODE, decodeKeyComment, ELEMENT_NODE, encodeKeyComment, parseHtmlFragment, TEXT_NODE } from './patch-guards'

export interface TextSlotRange {
  start: Comment
  end: Comment
}

export interface SlotScope {
  refs: Map<number | string, Node>
  textRanges: Map<number | string, TextSlotRange>
  blocks: Map<string, BlockAnchor>
  autoSlot: number
  hasDuplicateKey: boolean
}

export type KeyedEntry = { kind: 'el'; key: string; node: Element; scope: SlotScope } | { kind: 'range'; key: string; start: Comment; end: Comment; scope: SlotScope }

export interface BlockAnchor {
  id: string
  start: Comment
  end: Comment
  scope: SlotScope
  keys: Map<string, KeyedEntry>
  duplicateKey: boolean
}

export function createSlotScope(): SlotScope {
  return {
    refs: new Map<number | string, Node>(),
    textRanges: new Map<number | string, TextSlotRange>(),
    blocks: new Map<string, BlockAnchor>(),
    autoSlot: 0,
    hasDuplicateKey: false,
  }
}

export function findMatchingComment(start: Comment, openData: string, closeData: string, stop: Node | null): Comment | null {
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

export function findMatchingTextEnd(start: Comment, rawId: string, stop: Node | null): Comment | null {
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

function parseSlot(scope: SlotScope, raw: string): number | string {
  if (!raw) return scope.autoSlot++
  const n = Number(raw)
  const id: number | string = Number.isSafeInteger(n) && String(n) === raw ? n : raw
  if (typeof id === 'number' && id >= scope.autoSlot) scope.autoSlot = id + 1
  return id
}

function bindElementSlots(scope: SlotScope, el: Element) {
  const sid = el.getAttribute('data-kx-s')
  if (sid === null) return
  const trimmed = sid.trim()
  if (!trimmed) {
    scope.refs.set(parseSlot(scope, ''), el)
    return
  }
  for (const part of trimmed.split(/[\s,]+/)) {
    if (part) scope.refs.set(parseSlot(scope, part), el)
  }
}

function bindTextSlot(scope: SlotScope, start: Comment, end: Comment, id: number | string) {
  const parent = start.parentNode
  if (!parent) return
  for (let cur = start.nextSibling; cur && cur !== end; cur = cur.nextSibling) {
    if (cur.nodeType !== TEXT_NODE) {
      scope.textRanges.set(id, { start, end })
      return
    }
  }
  let cur: Node | null = start.nextSibling
  let textNode: Text | null = null
  while (cur && cur !== end) {
    const next: Node | null = cur.nextSibling
    if (!textNode) textNode = cur as Text
    else {
      textNode.data += (cur as Text).data
      parent.removeChild(cur)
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

export function hydrateBlockContent(block: BlockAnchor, templateHosts: WeakMap<DocumentFragment, HTMLTemplateElement>) {
  block.keys.clear()
  block.scope = createSlotScope()
  block.duplicateKey = false
  let hasRangeKeyed = false
  for (let cur: Node | null = block.start.nextSibling; cur && cur !== block.end;) {
    if (cur.nodeType === COMMENT_NODE) {
      const data = (cur as Comment).data
      if (data.startsWith('kx:b:')) {
        const bid = data.slice(5)
        const end = findMatchingComment(cur as Comment, data, '/kx:b:' + bid, block.end)
        cur = end ? end.nextSibling : cur.nextSibling
        continue
      }
      if (data.startsWith('kx:k:')) {
        const start = cur as Comment
        const rawKey = data.slice(5)
        const end = findMatchingComment(start, data, '/kx:k:' + rawKey, block.end)
        if (!end) {
          cur = start.nextSibling
          continue
        }
        hasRangeKeyed = true
        const key = decodeKeyComment(rawKey)
        if (block.keys.has(key)) {
          block.duplicateKey = true
          cur = end.nextSibling
          continue
        }
        const entryScope = createSlotScope()
        hydrateScope(entryScope, start.nextSibling, end, templateHosts)
        if (entryScope.hasDuplicateKey) block.scope.hasDuplicateKey = true
        block.keys.set(key, { kind: 'range', key, start, end, scope: entryScope })
        cur = end.nextSibling
        continue
      }
    }
    if (cur.nodeType === ELEMENT_NODE) {
      const el = cur as Element
      const key = el.getAttribute('data-kx-key') ?? el.getAttribute('data-livecell-key')
      if (key !== null) {
        if (block.keys.has(key)) {
          block.duplicateKey = true
          cur = cur.nextSibling
          continue
        }
        const entryScope = createSlotScope()
        bindElementSlots(entryScope, el)
        if (el.firstChild) hydrateScope(entryScope, el.firstChild, null, templateHosts)
        if (el.tagName === 'TEMPLATE') {
          const tpl = el as HTMLTemplateElement
          templateHosts.set(tpl.content, tpl)
          if (tpl.content.firstChild) hydrateScope(entryScope, tpl.content.firstChild, null, templateHosts)
        }
        if (entryScope.hasDuplicateKey) block.scope.hasDuplicateKey = true
        block.keys.set(key, { kind: 'el', key, node: el, scope: entryScope })
      }
    }
    cur = cur.nextSibling
  }
  if (!hasRangeKeyed) {
    hydrateScope(block.scope, block.start.nextSibling, block.end, templateHosts)
  }
  if (block.duplicateKey) block.scope.hasDuplicateKey = true
}

export function hydrateScope(scope: SlotScope, first: Node | null, stop: Node | null, templateHosts: WeakMap<DocumentFragment, HTMLTemplateElement>) {
  for (let cur = first; cur && cur !== stop;) {
    const next: Node | null = cur.nextSibling
    if (cur.nodeType === COMMENT_NODE) {
      const data = (cur as Comment).data
      if (data === 'kx:t' || data.startsWith('kx:t:')) {
        const rawId = data.length > 4 ? data.slice(5) : ''
        const end = findMatchingTextEnd(cur as Comment, rawId, stop)
        if (end) {
          const id = parseSlot(scope, rawId)
          bindTextSlot(scope, cur as Comment, end, id)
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
            duplicateKey: false,
          }
          hydrateBlockContent(blk, templateHosts)
          if (blk.duplicateKey || blk.scope.hasDuplicateKey) scope.hasDuplicateKey = true
          scope.blocks.set(bid, blk)
          cur = end.nextSibling
          continue
        }
      }
    } else if (cur.nodeType === ELEMENT_NODE) {
      const el = cur as Element
      bindElementSlots(scope, el)
      if (el.firstChild) hydrateScope(scope, el.firstChild, null, templateHosts)
      if (el.tagName === 'TEMPLATE') {
        const tpl = el as HTMLTemplateElement
        templateHosts.set(tpl.content, tpl)
        if (tpl.content.firstChild) hydrateScope(scope, tpl.content.firstChild, null, templateHosts)
      }
    }
    cur = next
  }
}

export function isLiveNodeInRoot(root: Element, node: Node | null | undefined, templateHosts: WeakMap<DocumentFragment, HTMLTemplateElement>): node is Node {
  if (!node) return false
  if (root.contains(node)) return true
  const docRoot = node.getRootNode()
  if (docRoot && docRoot !== node && docRoot.nodeType === 11) {
    let host = templateHosts.get(docRoot as DocumentFragment)
    while (host) {
      if (root.contains(host)) return true
      const parentRoot = host.getRootNode()
      host = parentRoot && parentRoot.nodeType === 11 ? templateHosts.get(parentRoot as DocumentFragment) : undefined
    }
  }
  return false
}

export function isLiveBlockInRoot(root: Element, block: BlockAnchor | undefined, templateHosts: WeakMap<DocumentFragment, HTMLTemplateElement>): block is BlockAnchor {
  return Boolean(block && !block.duplicateKey && block.start.parentNode && block.start.parentNode === block.end.parentNode && isLiveNodeInRoot(root, block.start, templateHosts))
}

export function itemNodes(entry: KeyedEntry): Node[] {
  if (entry.kind === 'el') return [entry.node]
  const out: Node[] = []
  for (let cur: Node | null = entry.start; cur; cur = cur.nextSibling) {
    out.push(cur)
    if (cur === entry.end) break
  }
  return out
}

export function refNode(block: BlockAnchor, beforeKey?: string | null): Node | null {
  if (beforeKey == null) return block.end
  const target = block.keys.get(String(beforeKey))
  if (!target) return null
  return target.kind === 'el' ? target.node : target.start
}

export function insertKeyedItem(block: BlockAnchor, key: string, html: string, before: Node, templateHosts: WeakMap<DocumentFragment, HTMLTemplateElement>): KeyedEntry | null {
  const parent = block.end.parentNode
  if (!parent) return null
  const frag = parseHtmlFragment(html, parent)
  const first = frag.firstChild
  const last = frag.lastChild
  if (first && last && first !== last && first.nodeType === COMMENT_NODE && last.nodeType === COMMENT_NODE) {
    const firstData = (first as Comment).data
    const lastData = (last as Comment).data
    if (firstData.startsWith('kx:k:') && lastData === '/' + firstData && decodeKeyComment(firstData.slice(5)) === key) {
      const start = first as Comment
      const end = last as Comment
      parent.insertBefore(frag, before)
      const entryScope = createSlotScope()
      hydrateScope(entryScope, start.nextSibling, end, templateHosts)
      return { kind: 'range', key, start, end, scope: entryScope }
    }
  }
  if (frag.childNodes.length === 1 && first && first.nodeType === ELEMENT_NODE) {
    const el = first as Element
    const attrKey = el.getAttribute('data-kx-key') ?? el.getAttribute('data-livecell-key')
    if (attrKey === key) {
      parent.insertBefore(frag, before)
      const entryScope = createSlotScope()
      bindElementSlots(entryScope, el)
      if (el.firstChild) hydrateScope(entryScope, el.firstChild, null, templateHosts)
      return { kind: 'el', key, node: el, scope: entryScope }
    }
  }
  const encoded = encodeKeyComment(key)
  const start = document.createComment('kx:k:' + encoded)
  const end = document.createComment('/kx:k:' + encoded)
  parent.insertBefore(start, before)
  parent.insertBefore(frag, before)
  parent.insertBefore(end, before)
  const entryScope = createSlotScope()
  hydrateScope(entryScope, start.nextSibling, end, templateHosts)
  return { kind: 'range', key, start, end, scope: entryScope }
}

export function findUniqueNestedRef(scope: SlotScope, id: number | string): Node | null {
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
