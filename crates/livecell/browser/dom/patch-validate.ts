import type { WireKeyedPatchOp, WireListKey, WirePatchOp } from '../protocol'
import { ELEMENT_NODE, isSafeAttrName, isSafeBoolProp, isSafeUrl, TEXT_NODE, URL_ATTRS } from './patch-guards'
import { isLiveBlockInRoot, isLiveNodeInRoot, type SlotScope } from './patch-hydrate'

export function listKeyToString(key: WireListKey): string {
  if ('Str' in key) return key.Str
  if ('UInt' in key) return String(key.UInt)
  return String(key.Int)
}

function isTextTarget(node: Node): boolean {
  return node.nodeType === TEXT_NODE || (node.nodeType === ELEMENT_NODE && (node as Element).tagName === 'TEXTAREA')
}

function validateKeyedOps(root: Element, scope: SlotScope, slot: number, ops: WireKeyedPatchOp[], templateHosts: WeakMap<DocumentFragment, HTMLTemplateElement>): boolean {
  const block = scope.blocks.get(String(slot))
  if (!isLiveBlockInRoot(root, block, templateHosts)) return false
  const keys = new Set<string>(block.keys.keys())
  const freshKeys = new Set<string>()
  for (const op of ops) {
    if ('Remove' in op) {
      const key = listKeyToString(op.Remove.key)
      if (!keys.has(key)) return false
      keys.delete(key)
      freshKeys.delete(key)
    } else if ('InsertBefore' in op) {
      const key = listKeyToString(op.InsertBefore.key)
      if (keys.has(key)) return false
      if (op.InsertBefore.before_key != null && !keys.has(listKeyToString(op.InsertBefore.before_key))) return false
      keys.add(key)
      freshKeys.add(key)
    } else if ('MoveBefore' in op) {
      const key = listKeyToString(op.MoveBefore.key)
      if (!keys.has(key)) return false
      if (op.MoveBefore.before_key != null && !keys.has(listKeyToString(op.MoveBefore.before_key))) return false
    } else if ('Replace' in op) {
      const key = listKeyToString(op.Replace.key)
      if (!keys.has(key)) return false
      freshKeys.add(key)
    } else {
      const key = listKeyToString(op.Patch.key)
      if (!keys.has(key)) return false
      if (!freshKeys.has(key)) {
        const entry = block.keys.get(key)
        if (!entry) return false
        if (!validateWireOpsInScope(root, entry.scope, op.Patch.ops, templateHosts)) return false
      }
    }
  }
  return true
}

export function validateWireOpsInScope(root: Element, scope: SlotScope, ops: WirePatchOp[], templateHosts: WeakMap<DocumentFragment, HTMLTemplateElement>): boolean {
  const replacedBlocks = new Set<string>()
  for (const op of ops) {
    if ('SetText' in op) {
      const node = scope.refs.get(op.SetText.slot)
      if (!isLiveNodeInRoot(root, node, templateHosts) || !isTextTarget(node)) return false
    } else if ('SetAttr' in op) {
      const el = scope.refs.get(op.SetAttr.slot)
      if (!isLiveNodeInRoot(root, el, templateHosts) || el.nodeType !== ELEMENT_NODE) return false
      if (!isSafeAttrName(op.SetAttr.name)) return false
      if (URL_ATTRS.has(op.SetAttr.name.toLowerCase()) && !isSafeUrl(op.SetAttr.value)) return false
    } else if ('RemoveAttr' in op) {
      const el = scope.refs.get(op.RemoveAttr.slot)
      if (!isLiveNodeInRoot(root, el, templateHosts) || el.nodeType !== ELEMENT_NODE || !isSafeAttrName(op.RemoveAttr.name)) return false
    } else if ('SetBoolProp' in op) {
      const el = scope.refs.get(op.SetBoolProp.slot)
      if (!isLiveNodeInRoot(root, el, templateHosts) || el.nodeType !== ELEMENT_NODE || !isSafeBoolProp(op.SetBoolProp.name)) return false
    } else if ('ReplaceBlock' in op) {
      const bid = String(op.ReplaceBlock.slot)
      if (!isLiveBlockInRoot(root, scope.blocks.get(bid), templateHosts)) return false
      replacedBlocks.add(bid)
    } else if ('PatchChild' in op) {
      const bid = String(op.PatchChild.slot)
      const block = scope.blocks.get(bid)
      if (!isLiveBlockInRoot(root, block, templateHosts)) return false
      if (!replacedBlocks.has(bid) && !validateWireOpsInScope(root, block.scope, op.PatchChild.ops, templateHosts)) return false
    } else if ('KeyedList' in op) {
      const bid = String(op.KeyedList.slot)
      if (!isLiveBlockInRoot(root, scope.blocks.get(bid), templateHosts)) return false
      if (!replacedBlocks.has(bid) && !validateKeyedOps(root, scope, op.KeyedList.slot, op.KeyedList.ops, templateHosts)) return false
    } else if ('FullSync' in op) {
      if (!op.FullSync.html && root.childNodes.length > 0) return false
    } else {
      return false
    }
  }
  return true
}
