import type { WireKeyedPatchOp, WireListKey, WirePatchOp } from '#runtime/protocol/index'
import { isRegionOp, validateRegionOp } from './patch-region'
import { ELEMENT_NODE, isSafeAttrName, isSafeBoolProp, isSafeUrl, isUrlAttr, parseHtmlFragment, TEXT_NODE } from './patch-guards'
import { createSlotScope, hydrateBlockContent, insertKeyedItem, isLiveBlockInRoot, isLiveNodeInRoot, type BlockAnchor, type KeyedEntry, type SlotScope } from './patch-hydrate'

interface SimulatedBlock {
  root: Element
  block: BlockAnchor
  templateHosts: WeakMap<DocumentFragment, HTMLTemplateElement>
}

interface SimulatedEntry {
  html: string
  hydrated: { root: Element; entry: KeyedEntry; templateHosts: WeakMap<DocumentFragment, HTMLTemplateElement> } | null
}

interface KeyedOverlay {
  added: Map<string, SimulatedEntry> | null
  removed: Set<string> | null
}

interface FrameValidationState {
  replacedBlocks: Map<SlotScope, Map<string, SimulatedBlock>>
  keyedOverlays: Map<BlockAnchor, KeyedOverlay>
  simulatedInputTypes: Map<Element, string>
}

function createValidationState(): FrameValidationState {
  return {
    replacedBlocks: new Map(),
    keyedOverlays: new Map(),
    simulatedInputTypes: new Map(),
  }
}

function isIllegalSimulatedFileValue(el: Element, lowerAttrName: string, value: string, state: FrameValidationState): boolean {
  if (lowerAttrName !== 'value' || el.tagName !== 'INPUT' || value === '') return false
  const effectiveType = state.simulatedInputTypes.get(el) ?? (el as HTMLInputElement).type
  return effectiveType === 'file'
}

export function listKeyToString(key: WireListKey): string {
  if ('Str' in key) return key.Str
  if ('UInt' in key) return String(key.UInt)
  return String(key.Int)
}

function isTextTarget(node: Node): boolean {
  return node.nodeType === TEXT_NODE || (node.nodeType === ELEMENT_NODE && (node as Element).tagName === 'TEXTAREA')
}

function createSimHost(contextParent: Node | null): Element {
  if (contextParent && contextParent.nodeType === ELEMENT_NODE) {
    const parentEl = contextParent as Element
    const ns = parentEl.namespaceURI
    if (ns && ns !== 'http://www.w3.org/1999/xhtml') {
      return document.createElementNS(ns, parentEl.localName || 'svg')
    }
  }
  return document.createElement('div')
}

function simulateBlockHtml(id: string, html: string, contextParent: Node | null): SimulatedBlock | null {
  const host = createSimHost(contextParent)
  const start = document.createComment('kx:b:' + id)
  const end = document.createComment('/kx:b:' + id)
  host.appendChild(start)
  host.appendChild(parseHtmlFragment(html, contextParent))
  host.appendChild(end)
  const simTemplateHosts = new WeakMap<DocumentFragment, HTMLTemplateElement>()
  const block: BlockAnchor = { id, start, end, scope: createSlotScope(), keys: new Map(), duplicateKey: false }
  hydrateBlockContent(block, simTemplateHosts)
  if (block.duplicateKey || block.scope.hasDuplicateKey) return null
  return { root: host, block, templateHosts: simTemplateHosts }
}

function simulateKeyedEntry(id: string, key: string, html: string, contextParent: Node | null): { root: Element; entry: KeyedEntry; templateHosts: WeakMap<DocumentFragment, HTMLTemplateElement> } | null {
  const host = createSimHost(contextParent)
  const start = document.createComment('kx:b:' + id)
  const end = document.createComment('/kx:b:' + id)
  host.appendChild(start)
  host.appendChild(end)
  const simTemplateHosts = new WeakMap<DocumentFragment, HTMLTemplateElement>()
  const block: BlockAnchor = { id, start, end, scope: createSlotScope(), keys: new Map(), duplicateKey: false }
  const entry = insertKeyedItem(block, key, html, end, simTemplateHosts)
  if (!entry || entry.scope.hasDuplicateKey) return null
  return { root: host, entry, templateHosts: simTemplateHosts }
}

function validateKeyedBlockOps(root: Element, block: BlockAnchor, ops: WireKeyedPatchOp[], templateHosts: WeakMap<DocumentFragment, HTMLTemplateElement>, state: FrameValidationState): boolean {
  if (!isLiveBlockInRoot(root, block, templateHosts)) return false
  let overlay = state.keyedOverlays.get(block)
  if (!overlay) {
    overlay = { added: null, removed: null }
    state.keyedOverlays.set(block, overlay)
  }

  const hasKey = (key: string): boolean => {
    if (overlay.added?.has(key)) return true
    if (overlay.removed?.has(key)) return false
    return block.keys.has(key)
  }

  for (const op of ops) {
    if ('Remove' in op) {
      const key = listKeyToString(op.Remove.key)
      if (!hasKey(key)) return false
      overlay.added?.delete(key)
      if (block.keys.has(key)) {
        if (!overlay.removed) overlay.removed = new Set()
        overlay.removed.add(key)
      }
    } else if ('InsertBefore' in op) {
      const key = listKeyToString(op.InsertBefore.key)
      if (hasKey(key)) return false
      if (op.InsertBefore.before_key != null && !hasKey(listKeyToString(op.InsertBefore.before_key))) return false
      overlay.removed?.delete(key)
      if (!overlay.added) overlay.added = new Map()
      overlay.added.set(key, { html: op.InsertBefore.html, hydrated: null })
    } else if ('MoveBefore' in op) {
      const key = listKeyToString(op.MoveBefore.key)
      if (!hasKey(key)) return false
      if (op.MoveBefore.before_key != null && !hasKey(listKeyToString(op.MoveBefore.before_key))) return false
    } else if ('Replace' in op) {
      const key = listKeyToString(op.Replace.key)
      if (!hasKey(key)) return false
      overlay.removed?.delete(key)
      if (!overlay.added) overlay.added = new Map()
      overlay.added.set(key, { html: op.Replace.html, hydrated: null })
    } else {
      const key = listKeyToString(op.Patch.key)
      if (!hasKey(key)) return false
      const fresh = overlay.added?.get(key)
      if (fresh) {
        if (!fresh.hydrated) {
          fresh.hydrated = simulateKeyedEntry(block.id, key, fresh.html, block.end.parentNode)
          if (!fresh.hydrated) return false
        }
        if (!validateWireOpsInScope(fresh.hydrated.root, fresh.hydrated.entry.scope, op.Patch.ops, fresh.hydrated.templateHosts, state)) return false
      } else {
        const entry = block.keys.get(key)
        if (!entry) return false
        if (!validateWireOpsInScope(root, entry.scope, op.Patch.ops, templateHosts, state)) return false
      }
    }
  }
  return true
}

export function validateWireOpsInScope(root: Element, scope: SlotScope, ops: WirePatchOp[], templateHosts: WeakMap<DocumentFragment, HTMLTemplateElement>, state: FrameValidationState = createValidationState()): boolean {
  for (const op of ops) {
    if ('SetText' in op) {
      const range = scope.textRanges.get(op.SetText.slot)
      if (range && range.start.parentNode && range.start.parentNode === range.end.parentNode && isLiveNodeInRoot(root, range.start, templateHosts)) continue
      const node = scope.refs.get(op.SetText.slot)
      if (!isLiveNodeInRoot(root, node, templateHosts) || !isTextTarget(node)) return false
    } else if ('SetAttr' in op) {
      const el = scope.refs.get(op.SetAttr.slot)
      if (!isLiveNodeInRoot(root, el, templateHosts) || el.nodeType !== ELEMENT_NODE) return false
      const target = el as Element
      if (!isSafeAttrName(op.SetAttr.name)) return false
      const lowerName = op.SetAttr.name.toLowerCase()
      if (isUrlAttr(target, lowerName) && !isSafeUrl(op.SetAttr.value)) return false
      if (isIllegalSimulatedFileValue(target, lowerName, op.SetAttr.value, state)) return false
      if (target.tagName === 'INPUT' && lowerName === 'type') {
        state.simulatedInputTypes.set(target, op.SetAttr.value.toLowerCase())
      }
    } else if ('RemoveAttr' in op) {
      const el = scope.refs.get(op.RemoveAttr.slot)
      if (!isLiveNodeInRoot(root, el, templateHosts) || el.nodeType !== ELEMENT_NODE || !isSafeAttrName(op.RemoveAttr.name)) return false
      const target = el as Element
      if (target.tagName === 'INPUT' && op.RemoveAttr.name.toLowerCase() === 'type') {
        state.simulatedInputTypes.set(target, 'text')
      }
    } else if ('SetBoolProp' in op) {
      const el = scope.refs.get(op.SetBoolProp.slot)
      if (!isLiveNodeInRoot(root, el, templateHosts) || el.nodeType !== ELEMENT_NODE || !isSafeBoolProp(op.SetBoolProp.name)) return false
    } else if ('ReplaceBlock' in op) {
      const bid = String(op.ReplaceBlock.slot)
      const block = scope.blocks.get(bid)
      if (!isLiveBlockInRoot(root, block, templateHosts)) return false
      const sim = simulateBlockHtml(bid, op.ReplaceBlock.html, block.start.parentNode)
      if (!sim) return false
      let scopeReplaced = state.replacedBlocks.get(scope)
      if (!scopeReplaced) {
        scopeReplaced = new Map()
        state.replacedBlocks.set(scope, scopeReplaced)
      }
      scopeReplaced.set(bid, sim)
    } else if ('PatchChild' in op) {
      const bid = String(op.PatchChild.slot)
      const sim = state.replacedBlocks.get(scope)?.get(bid)
      if (sim) {
        if (!validateWireOpsInScope(sim.root, sim.block.scope, op.PatchChild.ops, sim.templateHosts, state)) return false
        continue
      }
      const block = scope.blocks.get(bid)
      if (!isLiveBlockInRoot(root, block, templateHosts)) return false
      if (!validateWireOpsInScope(root, block.scope, op.PatchChild.ops, templateHosts, state)) return false
    } else if ('KeyedList' in op) {
      const bid = String(op.KeyedList.slot)
      const sim = state.replacedBlocks.get(scope)?.get(bid)
      if (sim) {
        if (!validateKeyedBlockOps(sim.root, sim.block, op.KeyedList.ops, sim.templateHosts, state)) return false
        continue
      }
      const block = scope.blocks.get(bid)
      if (!isLiveBlockInRoot(root, block, templateHosts)) return false
      if (!validateKeyedBlockOps(root, block, op.KeyedList.ops, templateHosts, state)) return false
    } else if (isRegionOp(op)) {
      if (!validateRegionOp(root, op)) return false
    } else if ('FullSync' in op) {
      if (!op.FullSync.html && root.childNodes.length > 0) return false
    } else {
      return false
    }
  }
  return true
}
