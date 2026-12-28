import type { WireKeyedPatchOp, WirePatchOp } from '#runtime/protocol/index'
import { captureUnconfirmedControlsInNodes, clearControlDirty, restoreUnconfirmedControlsInNodes } from './form-dirty'
import { atomicMoveNode, checkTemplateId, ELEMENT_NODE, isClientOpenState, isFormControl, isIllegalFileInputValue, isSafeAttrName, isSafeBoolProp, isSafeUrl, isUrlAttr, parseHtmlFragment, TEXT_NODE } from './patch-guards'
import { findUniqueNestedRef, hydrateBlockContent, insertKeyedItem, isLiveBlockInRoot, isLiveNodeInRoot, itemNodes, refNode, type SlotScope } from './patch-hydrate'
import { applyRegionOp, isRegionOp } from './patch-region'
import { listKeyToString } from './patch-validate'

const BOOL_PROP_DOM_MAP: Record<string, string> = {
  readonly: 'readOnly',
  novalidate: 'noValidate',
  formnovalidate: 'formNoValidate',
  autoplay: 'autoPlay',
  playsinline: 'playsInline',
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

export interface PatchApplyHost {
  readonly root: Element
  readonly templateHosts: WeakMap<DocumentFragment, HTMLTemplateElement>
  isProtected(el: Element, force?: boolean): boolean
  applyFullSyncOp(html: string, seq?: number, templateId?: number | string): boolean
  applyFullSyncWire(html: string): boolean
  onRegionMutated?(el: Element): void
}

export function applyOpInScope(host: PatchApplyHost, scope: SlotScope, op: KxedViewPatchOp, allowNestedFallback = false): boolean {
  switch (op.op) {
    case 'SetText': {
      const nextText = op.text == null ? '' : String(op.text)
      const range = scope.textRanges.get(op.id)
      if (range && range.start.parentNode && range.start.parentNode === range.end.parentNode && isLiveNodeInRoot(host.root, range.start, host.templateHosts)) {
        const parent = range.start.parentNode
        for (let cur = range.start.nextSibling; cur && cur !== range.end;) {
          const next = cur.nextSibling
          parent.removeChild(cur)
          cur = next
        }
        const textNode = document.createTextNode(nextText)
        parent.insertBefore(textNode, range.end)
        scope.textRanges.delete(op.id)
        scope.refs.set(op.id, textNode)
        return true
      }
      const node = scope.refs.get(op.id) ?? (allowNestedFallback ? findUniqueNestedRef(scope, op.id) : null)
      if (!isLiveNodeInRoot(host.root, node, host.templateHosts)) return false
      if (node.nodeType === TEXT_NODE) {
        ;(node as Text).data = nextText
        return true
      }
      if (node.nodeType === ELEMENT_NODE && (node as Element).tagName === 'TEXTAREA') {
        const area = node as HTMLTextAreaElement
        if (host.isProtected(area, false)) return true
        area.defaultValue = nextText
        area.value = nextText
        return true
      }
      return false
    }
    case 'SetAttr': {
      const el = scope.refs.get(op.id) ?? (allowNestedFallback ? findUniqueNestedRef(scope, op.id) : null)
      if (!isLiveNodeInRoot(host.root, el, host.templateHosts) || el.nodeType !== ELEMENT_NODE) return false
      if (!isSafeAttrName(op.name)) return false
      const val = op.value == null ? '' : String(op.value)
      if (isUrlAttr(el as Element, op.name) && !isSafeUrl(val)) return false
      if (isIllegalFileInputValue(el as Element, op.name, val)) return false
      if (op.name === 'value' && isFormControl(el)) {
        if (host.isProtected(el, op.force)) return true
        if (op.force) clearControlDirty(el)
        if (el.tagName === 'TEXTAREA') {
          ;(el as HTMLTextAreaElement).defaultValue = val
          el.value = val
          return true
        }
        if (el.tagName === 'INPUT') (el as HTMLInputElement).defaultValue = val
        el.value = val
      }
      ;(el as Element).setAttribute(op.name, val)
      return true
    }
    case 'RemoveAttr': {
      const el = scope.refs.get(op.id) ?? (allowNestedFallback ? findUniqueNestedRef(scope, op.id) : null)
      if (!isLiveNodeInRoot(host.root, el, host.templateHosts) || el.nodeType !== ELEMENT_NODE || !isSafeAttrName(op.name)) return false
      if (op.name === 'value' && isFormControl(el)) {
        if (host.isProtected(el, false)) return true
        ;(el as Element).removeAttribute(op.name)
        if (el.tagName === 'INPUT') {
          ;(el as HTMLInputElement).value = ''
        } else if (el.tagName === 'TEXTAREA') {
          ;(el as HTMLTextAreaElement).defaultValue = ''
          ;(el as HTMLTextAreaElement).value = ''
        }
        return true
      }
      if (isClientOpenState(el as Element, op.name)) return true
      if (op.name === 'checked' && (el as Element).tagName === 'INPUT') {
        const input = el as HTMLInputElement
        if (host.isProtected(input, false)) return true
        input.removeAttribute(op.name)
        input.defaultChecked = false
        input.checked = false
        return true
      }
      ;(el as Element).removeAttribute(op.name)
      return true
    }
    case 'SetBoolProp': {
      const el = scope.refs.get(op.id) ?? (allowNestedFallback ? findUniqueNestedRef(scope, op.id) : null)
      if (!isLiveNodeInRoot(host.root, el, host.templateHosts) || el.nodeType !== ELEMENT_NODE) return false
      if (!isSafeBoolProp(op.prop)) return false
      const enabled = Boolean(op.value)
      if (op.prop === 'checked' || op.prop === 'selected') {
        if (host.isProtected(el as Element, op.force)) return true
        if (op.force) clearControlDirty(el as Element)
      }
      const domProp = BOOL_PROP_DOM_MAP[op.prop.toLowerCase()] ?? op.prop
      ;(el as unknown as Record<string, unknown>)[domProp] = enabled
      if (op.prop === 'checked' && (el as Element).tagName === 'INPUT') (el as HTMLInputElement).defaultChecked = enabled
      else if (op.prop === 'selected' && (el as Element).tagName === 'OPTION') (el as HTMLOptionElement).defaultSelected = enabled
      if (op.prop !== 'checked' && op.prop !== 'selected') {
        if (enabled) (el as Element).setAttribute(op.prop, '')
        else (el as Element).removeAttribute(op.prop)
      }
      return true
    }
    case 'InsertBefore': {
      const block = scope.blocks.get(String(op.block))
      if (!isLiveBlockInRoot(host.root, block, host.templateHosts)) return false
      const ref = refNode(block, op.beforeKey)
      if (!ref) return false
      if (op.key != null) {
        const key = String(op.key)
        if (block.keys.has(key)) return false
        const entry = insertKeyedItem(block, key, op.html, ref, host.templateHosts)
        if (!entry) return false
        block.keys.set(key, entry)
        return true
      }
      const parent = block.end.parentNode
      if (!parent) return false
      parent.insertBefore(parseHtmlFragment(op.html, parent), ref)
      hydrateBlockContent(block, host.templateHosts)
      return !block.duplicateKey && !block.scope.hasDuplicateKey
    }
    case 'Remove': {
      if (op.block != null && op.key != null) {
        const block = scope.blocks.get(String(op.block))
        if (!isLiveBlockInRoot(host.root, block, host.templateHosts)) return false
        const key = String(op.key)
        const entry = block.keys.get(key)
        if (!entry) return false
        for (const node of itemNodes(entry)) node.parentNode?.removeChild(node)
        block.keys.delete(key)
        return true
      }
      if (op.id == null) return false
      const node = scope.refs.get(op.id)
      if (!isLiveNodeInRoot(host.root, node, host.templateHosts) || !node.parentNode) return false
      node.parentNode.removeChild(node)
      scope.refs.delete(op.id)
      return true
    }
    case 'Move': {
      const block = scope.blocks.get(String(op.block))
      if (!isLiveBlockInRoot(host.root, block, host.templateHosts)) return false
      const key = String(op.key)
      const entry = block.keys.get(key)
      const ref = refNode(block, op.beforeKey)
      if (!entry || !ref) return false
      if (op.beforeKey != null && String(op.beforeKey) === key) return true
      const parent = block.end.parentNode!
      for (const node of itemNodes(entry)) atomicMoveNode(parent, node, ref)
      return true
    }
    case 'ReplaceBlock': {
      const block = scope.blocks.get(String(op.block))
      if (!isLiveBlockInRoot(host.root, block, host.templateHosts)) return false
      const parent = block.start.parentNode!
      const oldNodes: Node[] = []
      for (let cur = block.start.nextSibling; cur && cur !== block.end; cur = cur.nextSibling) oldNodes.push(cur)
      const captured = captureUnconfirmedControlsInNodes(oldNodes, host.root)
      for (const node of oldNodes) parent.removeChild(node)
      parent.insertBefore(parseHtmlFragment(op.html, parent), block.end)
      hydrateBlockContent(block, host.templateHosts)
      const ok = !block.duplicateKey && !block.scope.hasDuplicateKey
      if (ok && captured.length > 0) {
        const newNodes: Node[] = []
        for (let cur = block.start.nextSibling; cur && cur !== block.end; cur = cur.nextSibling) newNodes.push(cur)
        restoreUnconfirmedControlsInNodes(newNodes, captured, host.root)
      }
      return ok
    }
    case 'FullSync': {
      if (op.templateId != null) checkTemplateId(op.templateId)
      return host.applyFullSyncOp(op.html, op.seq, op.templateId)
    }
    default:
      return false
  }
}

export function applyKeyedWireOp(host: PatchApplyHost, scope: SlotScope, slot: number, op: WireKeyedPatchOp): boolean {
  if ('Remove' in op) return applyOpInScope(host, scope, { op: 'Remove', block: slot, key: listKeyToString(op.Remove.key) })
  if ('InsertBefore' in op) {
    return applyOpInScope(host, scope, {
      op: 'InsertBefore',
      block: slot,
      beforeKey: op.InsertBefore.before_key ? listKeyToString(op.InsertBefore.before_key) : null,
      key: listKeyToString(op.InsertBefore.key),
      html: op.InsertBefore.html,
    })
  }
  if ('MoveBefore' in op) {
    return applyOpInScope(host, scope, {
      op: 'Move',
      block: slot,
      key: listKeyToString(op.MoveBefore.key),
      beforeKey: op.MoveBefore.before_key ? listKeyToString(op.MoveBefore.before_key) : null,
    })
  }
  const block = scope.blocks.get(String(slot))
  if (!isLiveBlockInRoot(host.root, block, host.templateHosts)) return false
  if ('Replace' in op) {
    const key = listKeyToString(op.Replace.key)
    const entry = block.keys.get(key)
    if (!entry) return false
    const nodes = itemNodes(entry)
    const anchor = nodes[0]
    if (!anchor?.parentNode) return false
    const captured = captureUnconfirmedControlsInNodes(nodes, host.root)
    const newEntry = insertKeyedItem(block, key, op.Replace.html, anchor, host.templateHosts)
    if (!newEntry) return false
    for (const node of nodes) node.parentNode?.removeChild(node)
    block.keys.set(key, newEntry)
    if (captured.length > 0) restoreUnconfirmedControlsInNodes(itemNodes(newEntry), captured, host.root)
    return true
  }
  const entry = block.keys.get(listKeyToString(op.Patch.key))
  if (!entry) return false
  for (const subOp of op.Patch.ops) {
    if (!applyWireOpInScope(host, entry.scope, subOp)) return false
  }
  return true
}

export function applyWireOpInScope(host: PatchApplyHost, scope: SlotScope, op: WirePatchOp): boolean {
  if ('SetText' in op) return applyOpInScope(host, scope, { op: 'SetText', id: op.SetText.slot, text: op.SetText.text })
  if ('SetAttr' in op) return applyOpInScope(host, scope, { op: 'SetAttr', id: op.SetAttr.slot, name: op.SetAttr.name, value: op.SetAttr.value, force: op.SetAttr.force })
  if ('RemoveAttr' in op) return applyOpInScope(host, scope, { op: 'RemoveAttr', id: op.RemoveAttr.slot, name: op.RemoveAttr.name })
  if ('SetBoolProp' in op) return applyOpInScope(host, scope, { op: 'SetBoolProp', id: op.SetBoolProp.slot, prop: op.SetBoolProp.name, value: op.SetBoolProp.enabled })
  if ('ReplaceBlock' in op) return applyOpInScope(host, scope, { op: 'ReplaceBlock', block: op.ReplaceBlock.slot, html: op.ReplaceBlock.html })
  if ('PatchChild' in op) {
    const block = scope.blocks.get(String(op.PatchChild.slot))
    if (!isLiveBlockInRoot(host.root, block, host.templateHosts)) return false
    for (const subOp of op.PatchChild.ops) {
      if (!applyWireOpInScope(host, block.scope, subOp)) return false
    }
    return true
  }
  if ('KeyedList' in op) {
    const block = scope.blocks.get(String(op.KeyedList.slot))
    if (!isLiveBlockInRoot(host.root, block, host.templateHosts)) return false
    for (const keyedOp of op.KeyedList.ops) {
      if (!applyKeyedWireOp(host, scope, op.KeyedList.slot, keyedOp)) return false
    }
    return true
  }
  if (isRegionOp(op)) {
    const mutated = applyRegionOp(host.root, op)
    if (!mutated) return false
    host.onRegionMutated?.(mutated)
    return true
  }
  if ('FullSync' in op) return host.applyFullSyncWire(op.FullSync.html)
  return false
}
