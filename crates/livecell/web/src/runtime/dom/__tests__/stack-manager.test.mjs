import { expect, it } from 'vite-plus/test'
import { KxedAssetRegistry } from '#runtime/transport/asset-registry'
import { ModalStack } from '../stack-manager'

class MiniNode {
  constructor(tag) {
    this.tagName = tag
    this.parentNode = null
    this.children = []
    this.attributes = new Map()
    this.style = {}
    this.isConnected = true
    this.listeners = new Map()
  }
  get inert() {
    return this.attributes.has('inert')
  }
  hasAttribute(name) {
    return this.attributes.has(name)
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
  closest(selector) {
    expect(selector).toBe('[data-kxed-portal]')
    return this.attributes.has('data-kxed-portal') ? this : (this.parentNode?.closest(selector) ?? null)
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

it('ModalStack 把浮层传送到 body，保留 Alpine scope、管理 inert，并在 morph 前后搬回搬出', () => {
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
  expect(portal, 'portal 容器创建在 body 末尾').toBeTruthy()
  expect(drawer.parentNode, '抽屉脱离顶栏进入 portal').toBe(portal)
  expect(drawer._x_dataStack, '传送出去的节点保留 Alpine scope 栈').toBe(topbar._x_dataStack)
  expect(page.getAttribute('inert'), '页面根节点变为 inert').toBe('')
  expect(stack.isTop(first)).toBe(true)

  const second = stack.push({ element: modal, modal: true, portal: true })
  expect(stack.isTop(first)).toBe(false)
  expect(stack.isTop(second)).toBe(true)
  expect(drawer.inert, '嵌套弹窗打开时下层浮层变为 inert').toBe(true)
  expect(modal.inert).toBe(false)
  expect(Number(modal.style.zIndex) > Number(drawer.style.zIndex)).toBeTruthy()

  stack.suspendPortals()
  expect(drawer.parentNode, 'morph 前抽屉回到原父节点').toBe(topbar)
  expect(drawer._x_dataStack, 'morph 期间清掉借来的栈').toBe(undefined)
  stack.resumePortals()
  expect(drawer.parentNode, 'morph 后抽屉重新进入 portal').toBe(portal)
  expect(drawer._x_dataStack).toBe(topbar._x_dataStack)

  stack.remove(second)
  expect(modal.parentNode).toBe(page)
  expect(drawer.inert).toBe(false)
  expect(page.getAttribute('inert'), '第一个浮层仍打开时页面保持 inert').toBe('')

  stack.remove(first)
  expect(drawer.parentNode).toBe(topbar)
  expect(page.getAttribute('inert'), '栈清空时取消页面 inert').toBe(null)
})

it('传送出去的控件丢失焦点后不滚动地拿回来，焦点已移走或控件已离开浮层时除外', async () => {
  const { body, page } = setupPage()
  const drawer = page.appendChild(new MiniNode('DIV'))
  const buttons = Array.from({ length: 4 }, () => {
    const button = drawer.appendChild(new MiniNode('BUTTON'))
    button.focus = (options) => {
      expect(options.preventScroll).toBe(true)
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
        expect(document.activeElement === expected, JSON.stringify({ index: buttons.indexOf(button), moved, removed })).toBeTruthy()
        if (removed) drawer.append(button)
      }
    }
  }
  document.activeElement = buttons[0]
  stack.remove(entry)
  document.activeElement = body
  stack.push({ element: drawer, modal: true, portal: true })
  await Promise.resolve()
  expect(document.activeElement === buttons[0]).toBeTruthy()
})

it('KxedAssetRegistry 登记 data-kxed-bundle 里的 key，缺的样式并行加载', async () => {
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
  expect(head.children.length).toBe(3)
  expect(head.children[1].getAttribute('data-kxed-asset')).toBe('style:file:assets/a.css:1111111111111111')
  expect(head.children[2].getAttribute('data-kxed-asset')).toBe('style:file:assets/b.css:2222222222222222')
  head.children[2].listeners.get('load')()
  head.children[1].listeners.get('load')()
  await installPromise
})
