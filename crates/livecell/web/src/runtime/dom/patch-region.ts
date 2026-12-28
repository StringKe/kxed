import type { WirePatchOp } from '#runtime/protocol/index'
import { patchDomTree } from './dom-tree-patch'
import { atomicMoveNode, parseHtmlFragment } from './patch-guards'

function escapeAttrValue(value: string): string {
  return value.replace(/\\/g, '\\\\').replace(/"/g, '\\"')
}

function matchesRef(el: Element, kind: 'id' | 'key', value: string): boolean {
  if (kind === 'id') return el.id === value
  return el.getAttribute('data-livecell-key') === value || el.getAttribute('data-kx-key') === value
}

// 严格按页内唯一稳定标识查找目标元素：找不到或匹配超过 1 个一律返回 null（触发 desynced 恢复，绝不猜测）。
export function findUniqueRegion(root: Element, ref: string): Element | null {
  let kind: 'id' | 'key'
  let value: string
  if (ref.startsWith('id:')) {
    kind = 'id'
    value = ref.slice(3)
  } else if (ref.startsWith('key:')) {
    kind = 'key'
    value = ref.slice(4)
  } else {
    return null
  }
  if (!value) return null
  const escaped = escapeAttrValue(value)
  const selector = kind === 'id' ? `[id="${escaped}"]` : `[data-livecell-key="${escaped}"], [data-kx-key="${escaped}"]`
  const matches: Element[] = []
  if (matchesRef(root, kind, value)) matches.push(root)
  for (const el of Array.from(root.querySelectorAll(selector))) {
    matches.push(el)
    if (matches.length > 1) return null
  }
  return matches.length === 1 ? matches[0] : null
}

export function isRegionOp(op: WirePatchOp): boolean {
  return 'RegionPatch' in op || 'RegionInsert' in op || 'RegionRemove' in op || 'RegionMove' in op
}

export function validateRegionOp(root: Element, op: WirePatchOp): boolean {
  if ('RegionPatch' in op) {
    return findUniqueRegion(root, op.RegionPatch.target) !== null
  }
  if ('RegionInsert' in op) {
    const parent = findUniqueRegion(root, op.RegionInsert.parent)
    if (!parent) return false
    if (op.RegionInsert.before != null) {
      const before = findUniqueRegion(root, op.RegionInsert.before)
      if (!before || before.parentNode !== parent) return false
    }
    return true
  }
  if ('RegionRemove' in op) {
    const el = findUniqueRegion(root, op.RegionRemove.target)
    return Boolean(el && el !== root && el.parentNode)
  }
  if ('RegionMove' in op) {
    const parent = findUniqueRegion(root, op.RegionMove.parent)
    const target = findUniqueRegion(root, op.RegionMove.target)
    if (!parent || !target || target.parentNode !== parent) return false
    if (op.RegionMove.before != null) {
      const before = findUniqueRegion(root, op.RegionMove.before)
      if (!before || before.parentNode !== parent) return false
    }
    return true
  }
  return false
}

export function applyRegionOp(root: Element, op: WirePatchOp): Element | null {
  if ('RegionPatch' in op) {
    const el = findUniqueRegion(root, op.RegionPatch.target)
    if (!el) return null
    return patchDomTree(el, op.RegionPatch.html)
  }
  if ('RegionInsert' in op) {
    const parent = findUniqueRegion(root, op.RegionInsert.parent)
    if (!parent) return null
    const before = op.RegionInsert.before != null ? findUniqueRegion(root, op.RegionInsert.before) : null
    if (op.RegionInsert.before != null && (!before || before.parentNode !== parent)) return null
    const frag = parseHtmlFragment(op.RegionInsert.html, parent)
    parent.insertBefore(frag, before)
    return parent
  }
  if ('RegionRemove' in op) {
    const el = findUniqueRegion(root, op.RegionRemove.target)
    if (!el || el === root || !el.parentElement) return null
    const parent = el.parentElement
    el.remove()
    return parent
  }
  if ('RegionMove' in op) {
    const parent = findUniqueRegion(root, op.RegionMove.parent)
    const target = findUniqueRegion(root, op.RegionMove.target)
    if (!parent || !target || target.parentNode !== parent) return null
    const before = op.RegionMove.before != null ? findUniqueRegion(root, op.RegionMove.before) : null
    if (op.RegionMove.before != null && (!before || before.parentNode !== parent)) return null
    if (target !== before) atomicMoveNode(parent, target, before)
    return parent
  }
  return null
}
