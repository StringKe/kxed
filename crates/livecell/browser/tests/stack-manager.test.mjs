import assert from 'node:assert/strict'
import { test } from 'vitest'
import { KxedAssetRegistry } from '../assets/registry.ts'
import { ModalStack } from '../dom/stack-manager.ts'
import { inkMetrics } from '../extensions/tabs.ts'

class MiniNode {
  constructor(tag) {
    this.tagName = tag
    this.parentNode = null
    this.children = []
    this.attributes = new Map()
    this.style = {}
    this.inert = false
    this.isConnected = true
    this.listeners = new Map()
  }
  setAttribute(name, value) {
    this.attributes.set(name, String(value))
  }
  getAttribute(name) {
    return this.attributes.get(name) ?? null
  }
  removeAttribute(name) {
    this.attributes.delete(name)
  }
  append(node) {
    if (node.parentNode) node.parentNode.removeChild(node)
    node.parentNode = this
    this.children.push(node)
  }
  appendChild(node) {
    this.append(node)
    return node
  }
  insertBefore(node, ref) {
    if (node.parentNode) node.parentNode.removeChild(node)
    node.parentNode = this
    const index = ref ? this.children.indexOf(ref) : -1
    if (index >= 0) this.children.splice(index, 0, node)
    else this.children.push(node)
    return node
  }
  removeChild(node) {
    const index = this.children.indexOf(node)
    if (index >= 0) this.children.splice(index, 1)
    node.parentNode = null
    return node
  }
  remove() {
    this.parentNode?.removeChild(this)
  }
  contains(other) {
    let cur = other
    while (cur) {
      if (cur === this) return true
      cur = cur.parentNode
    }
    return false
  }
  querySelector(selector) {
    if (selector === ':scope > [data-kxed-portal]') return this.children.find((c) => c.attributes.has('data-kxed-portal')) ?? null
    return null
  }
  querySelectorAll(selector) {
    if (selector === '[data-kxed-asset]') return this.children.filter((c) => c.attributes.has('data-kxed-asset'))
    return []
  }
  addEventListener(type, fn) {
    this.listeners.set(type, fn)
  }
}

function setupPage() {
  const body = new MiniNode('BODY')
  const page = new MiniNode('MAIN')
  page.setAttribute('data-livecell-page', 'p1')
  body.append(page)

  globalThis.document = {
    body,
    documentElement: new MiniNode('HTML'),
    createElement: (tag) => new MiniNode(tag.toUpperCase()),
    createComment: (text) => new MiniNode(`#comment:${text}`),
    querySelector: (selector) => (selector === '[data-livecell-page]' ? page : null),
  }
  return { body, page }
}

test('ModalStack portals overlays to body, preserves Alpine scope, manages inert and morph round-trip', () => {
  const { body, page } = setupPage()
  const topbar = new MiniNode('HEADER')
  topbar._x_dataStack = [{ kxedOpen: () => true }]
  const drawer = new MiniNode('DIV')
  const modal = new MiniNode('DIV')
  topbar.append(drawer)
  page.append(topbar)
  page.append(modal)
  const stack = new ModalStack()
  const first = stack.push({ element: drawer, modal: true, portal: true })
  const portal = body.querySelector(':scope > [data-kxed-portal]')
  assert.ok(portal, 'portal container is created at end of body')
  assert.equal(drawer.parentNode, portal, 'drawer escapes topbar into portal')
  assert.equal(drawer._x_dataStack, topbar._x_dataStack, 'Alpine scope stack is preserved on portaled node')
  assert.equal(page.getAttribute('inert'), '', 'page root becomes inert')
  assert.equal(stack.isTop(first), true)

  const second = stack.push({ element: modal, modal: true, portal: true })
  assert.equal(stack.isTop(first), false)
  assert.equal(stack.isTop(second), true)
  assert.equal(drawer.inert, true, 'lower overlay becomes inert when nested modal opens')
  assert.equal(modal.inert, false)
  assert.ok(Number(modal.style.zIndex) > Number(drawer.style.zIndex))

  stack.suspendPortals()
  assert.equal(drawer.parentNode, topbar, 'drawer returns to original parent before morph')
  assert.equal(drawer._x_dataStack, undefined, 'borrowed stack is cleared during morph')
  stack.resumePortals()
  assert.equal(drawer.parentNode, portal, 'drawer re-enters portal after morph')
  assert.equal(drawer._x_dataStack, topbar._x_dataStack)

  stack.remove(second)
  assert.equal(modal.parentNode, page)
  assert.equal(drawer.inert, false)
  assert.equal(page.getAttribute('inert'), '', 'page stays inert while first overlay remains open')

  stack.remove(first)
  assert.equal(drawer.parentNode, topbar)
  assert.equal(page.getAttribute('inert'), null, 'page inert clears when stack empties')
})

test('a portaled control regains lost focus without scrolling, unless focus moved or the control left the overlay', async () => {
  const { body, page } = setupPage()
  const drawer = page.appendChild(new MiniNode('DIV'))
  const buttons = Array.from({ length: 4 }, () => {
    const button = drawer.appendChild(new MiniNode('BUTTON'))
    button.focus = (options) => {
      assert.equal(options.preventScroll, true)
      document.activeElement = button
    }
    return button
  })
  const stack = new ModalStack()
  const entry = stack.push({ element: drawer, modal: true, portal: true })
  for (const button of buttons) {
    for (const moved of [false, true]) {
      for (const removed of [false, true]) {
        document.activeElement = button
        stack.suspendPortals()
        if (removed) page.append(button)
        document.activeElement = moved ? drawer : body
        stack.resumePortals()
        await Promise.resolve()
        const expected = moved ? drawer : removed ? body : button
        assert.ok(document.activeElement === expected, JSON.stringify({ index: buttons.indexOf(button), moved, removed }))
        if (removed) drawer.append(button)
      }
    }
  }
  document.activeElement = buttons[0]
  stack.remove(entry)
  document.activeElement = body
  stack.push({ element: drawer, modal: true, portal: true })
  await Promise.resolve()
  assert.ok(document.activeElement === buttons[0])
})

test('KxedAssetRegistry seeds data-kxed-bundle keys and loads missing styles in parallel', async () => {
  const head = new MiniNode('HEAD')
  const bundled = new MiniNode('LINK')
  bundled.setAttribute('data-kxed-asset', 'style:file:assets/style.css:0123456789abcdef')
  bundled.setAttribute('data-kxed-bundle', 'style:file:assets/tokens.css:aaaaaaaaaaaaaaaa style:file:assets/widget.css:bbbbbbbbbbbbbbbb')
  head.append(bundled)

  globalThis.document = {
    head,
    createElement: (tag) => new MiniNode(tag.toUpperCase()),
  }
  globalThis.window = { location: { href: 'http://localhost/' } }

  const registry = new KxedAssetRegistry()
  const installPromise = registry.install(
    [
      { kind: 'style', key: 'style:file:assets/widget.css:bbbbbbbbbbbbbbbb', source: { kind: 'file', url: 'assets/bbbbbbbbbbbbbbbb/widget.css' } },
      { kind: 'style', key: 'style:file:assets/a.css:1111111111111111', source: { kind: 'file', url: 'assets/1111111111111111/a.css' } },
      { kind: 'style', key: 'style:file:assets/b.css:2222222222222222', source: { kind: 'file', url: 'assets/2222222222222222/b.css' } },
    ],
    '/_livecell',
  )

  // Both non-bundled styles are appended immediately in declared order (parallel, not serial).
  assert.equal(head.children.length, 3)
  assert.equal(head.children[1].getAttribute('data-kxed-asset'), 'style:file:assets/a.css:1111111111111111')
  assert.equal(head.children[2].getAttribute('data-kxed-asset'), 'style:file:assets/b.css:2222222222222222')
  head.children[2].listeners.get('load')()
  head.children[1].listeners.get('load')()
  await installPromise
})

test('inkMetrics computes RTL offset from right edge with negative scrollLeft', () => {
  const list = {
    scrollTop: 0,
    scrollLeft: -50,
    getAttribute: () => null,
    getBoundingClientRect: () => ({ left: 0, right: 300, top: 0, width: 300, height: 40 }),
    closest: (sel) => (sel === '[dir="rtl"]' ? {} : null),
  }
  const tab = {
    getBoundingClientRect: () => ({ left: 200, right: 270, top: 0, width: 70, height: 40 }),
    closest: () => null,
  }
  const prev = globalThis.getComputedStyle
  globalThis.getComputedStyle = () => ({ direction: 'rtl' })
  try {
    assert.deepEqual(inkMetrics(list, tab), { offset: -80, length: 70 })
  } finally {
    globalThis.getComputedStyle = prev
  }
})
