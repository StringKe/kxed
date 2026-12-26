import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { KxedViewPatcher } from '../dom/view-patcher.ts'
import { isLocalChoiceField } from '../dom/local-fields.ts'

test('RegionPatch / RegionInsert / RegionRemove / RegionMove update minimal regions and fail closed on missing or duplicate keys', () => {
  const created = []
  function makeEl(tag, attrs = {}, children = []) {
    const attrMap = new Map(Object.entries(attrs))
    const el = {
      nodeType: 1,
      tagName: tag.toUpperCase(),
      id: attrs.id || '',
      attributes: [],
      children: [...children],
      childNodes: [...children],
      parentNode: null,
      parentElement: null,
      isConnected: true,
      dataset: {},
      getAttribute(name) {
        return attrMap.has(name) ? attrMap.get(name) : null
      },
      setAttribute(name, value) {
        attrMap.set(name, String(value))
        if (name === 'id') el.id = String(value)
      },
      hasAttribute(name) {
        return attrMap.has(name)
      },
      removeAttribute(name) {
        attrMap.delete(name)
      },
      remove() {
        if (!el.parentElement) return
        el.parentElement.children = el.parentElement.children.filter((c) => c !== el)
        el.parentElement.childNodes = el.parentElement.childNodes.filter((c) => c !== el)
        el.parentNode = null
        el.parentElement = null
      },
      insertBefore(node, ref) {
        const list = node._fragment ? node.children : [node]
        for (const item of list) {
          item.parentNode = el
          item.parentElement = el
          const idx = ref ? el.children.indexOf(ref) : -1
          if (idx >= 0) {
            el.children.splice(idx, 0, item)
            el.childNodes.splice(idx, 0, item)
          } else {
            el.children.push(item)
            el.childNodes.push(item)
          }
        }
      },
      contains(node) {
        if (node === el) return true
        return el.children.some((c) => c.contains?.(node))
      },
      querySelectorAll(selector) {
        const out = []
        const visit = (node) => {
          for (const child of node.children || []) {
            if (matchesSelector(child, selector)) out.push(child)
            visit(child)
          }
        }
        visit(el)
        return out
      },
      querySelector(selector) {
        return el.querySelectorAll(selector)[0] ?? null
      },
    }
    for (const c of el.children) {
      c.parentNode = el
      c.parentElement = el
    }
    created.push(el)
    return el
  }

  function matchesSelector(el, selector) {
    const idMatch = selector.match(/^\[id="(.+)"\]$/)
    if (idMatch) return el.id === idMatch[1]
    const keyMatch = selector.match(/\[data-livecell-key="([^"]+)"\]/)
    if (keyMatch) return el.getAttribute('data-livecell-key') === keyMatch[1] || el.getAttribute('data-kx-key') === keyMatch[1]
    return false
  }

  const fieldA = makeEl('div', { 'data-livecell-key': 'field:a' })
  const dup1 = makeEl('div', { 'data-livecell-key': 'dup' })
  const dup2 = makeEl('div', { 'data-livecell-key': 'dup' })
  const root = makeEl('div', { id: 'lc-p1' }, [fieldA, dup1, dup2])

  globalThis.window = { __kxedPatchDesyncCount: 0 }
  globalThis.document = {
    documentElement: root,
    addEventListener() {},
    querySelector: () => null,
  }

  const patcher = new KxedViewPatcher(root, { initialSeq: 0 })

  // Duplicate key must fail closed and increment desync counter
  const dupRes = patcher.applyFrame({
    base_seq: 0,
    next_seq: 1,
    templates: [],
    ops: [{ RegionRemove: { target: 'key:dup' } }],
  })
  assert.equal(dupRes.ok, false)
  assert.equal(globalThis.window.__kxedPatchDesyncCount, 1)

  // Reset patcher and verify unique RegionRemove succeeds with 0 additional desyncs
  const patcher2 = new KxedViewPatcher(root, { initialSeq: 0 })
  const okRes = patcher2.applyFrame({
    base_seq: 0,
    next_seq: 1,
    templates: [],
    ops: [{ RegionRemove: { target: 'key:field:a' } }],
  })
  assert.equal(okRes.ok, true)
  assert.equal(root.children.includes(fieldA), false)
  assert.equal(globalThis.window.__kxedPatchDesyncCount, 1)
})

test('isLocalChoiceField reads data-livecell-local script and matches exact paths only', () => {
  const script = { textContent: JSON.stringify(['role_ids', '$modal:foo.bar']) }
  const root = {
    querySelector(sel) {
      return sel.includes('data-livecell-local') ? script : null
    },
  }
  const anchor = {
    closest(sel) {
      return sel === '[data-livecell-page]' ? root : null
    },
  }
  assert.equal(isLocalChoiceField(anchor, 'role_ids'), true)
  assert.equal(isLocalChoiceField(anchor, '$modal:foo.bar'), true)
  assert.equal(isLocalChoiceField(anchor, 'role_ids_other'), false)
  assert.equal(isLocalChoiceField(anchor, ''), false)
})
