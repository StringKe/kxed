import type { DomPatchOptions } from '#runtime/dom/dom-tree-patch'
import { expect, it, vi } from 'vite-plus/test'
import { defined } from '#tests/defined'
import { fake } from '#tests/fake'
import { KxedHooks } from '../hooks'

type Listener = (event: { target: unknown }) => void

class FakeEvent {
  type: string
  detail: unknown

  constructor(type: string, options: { detail?: unknown } = {}) {
    this.type = type
    this.detail = options.detail
  }
}

// 只实现离场逻辑用到的 DOM 面：父子关系、兄弟、dataset、style、事件监听、CSS 动画与按类名和 key 的查询。
// 与浏览器一致，离场中的节点每次插回 DOM 都从头开始一段新动画。
class FakeNode {
  key: string | null
  children: FakeNode[] = []
  parentElement: FakeNode | null = null
  dataset: Record<string, string | undefined> = {}
  style: Record<string, string> = {}
  offsetHeight = 48
  listeners = new Map<Listener, string>()
  animations: { currentTime: number }[] = []
  root?: boolean
  stack?: boolean
  runtime?: boolean

  constructor(key: string | null = null) {
    this.key = key
  }
  addEventListener(type: string, handler: Listener) {
    this.listeners.set(handler, type)
  }
  removeEventListener(_type: string, handler: Listener) {
    this.listeners.delete(handler)
  }
  fire(type: string, target: FakeNode = this) {
    for (const [handler, name] of this.listeners) if (name === type) handler({ target })
  }
  getAnimations() {
    return this.animations
  }
  get isConnected() {
    let node: FakeNode = this
    while (node.parentElement) node = node.parentElement
    return node.root === true
  }
  get nextElementSibling() {
    const siblings = this.parentElement?.children ?? []
    return siblings[siblings.indexOf(this) + 1] ?? null
  }
  get previousElementSibling() {
    const siblings = this.parentElement?.children ?? []
    return siblings[siblings.indexOf(this) - 1] ?? null
  }
  get firstElementChild() {
    return this.children[0] ?? null
  }
  getAttribute(name: string) {
    return name === 'data-livecell-key' ? this.key : null
  }
  append(...nodes: FakeNode[]) {
    for (const node of nodes) this.insertBefore(node, null)
    return this
  }
  insertBefore(node: FakeNode, before: FakeNode | null) {
    node.remove()
    node.parentElement = this
    const at = before ? this.children.indexOf(before) : -1
    this.children.splice(at < 0 ? this.children.length : at, 0, node)
    if (node.dataset.state === 'leaving') node.animations = [{ currentTime: 0 }]
  }
  remove() {
    if (!this.parentElement) return
    this.parentElement.children.splice(this.parentElement.children.indexOf(this), 1)
    this.parentElement = null
  }
  querySelectorAll(selector: string): FakeNode[] {
    const matchers: Record<string, (node: FakeNode) => unknown> = { '.kxed-notification[data-livecell-key]': (node) => node.key, '.kxed-notification[data-livecell-runtime]': (node) => node.runtime }
    const matches = defined(matchers[selector], selector)
    expect(matches, selector).toBeTruthy()
    return this.children.flatMap((child) => [...(matches(child) ? [child] : []), ...child.querySelectorAll(selector)])
  }
  querySelector(selector: string): FakeNode | null {
    if (selector === 'script[type="application/json"][data-kx-hydrate]') return null
    expect(selector).toBe('.kxed-notifications')
    for (const child of this.children) {
      const found = child.stack ? child : child.querySelector(selector)
      if (found) return found
    }
    return null
  }
  closest(selector: string): FakeNode | null {
    expect(selector).toBe('.kxed-notifications')
    return this.stack ? this : (this.parentElement?.closest(selector) ?? null)
  }
}

// 替身 morph 与 Alpine morph 对 key 的处理一致：子节点按新 HTML 的 key 顺序重排，缺的摘掉、新的创建，留下的节点换成服务端属性；服务端 HTML 从不带 data-state，所以留下的节点 data-state 被清掉。
function notificationsPage(duration: string, keys = ['a', 'b']) {
  const root = new FakeNode()
  root.root = true
  const list = new FakeNode()
  const nodes = keys.map((key) => new FakeNode(`notification:${key}`))
  root.append(list.append(...nodes))
  vi.stubGlobal('CustomEvent', class {})
  vi.stubGlobal('getComputedStyle', () => ({ animationDuration: duration }))
  vi.stubGlobal('window', {
    dispatchEvent: () => true,
    Kxed: {
      patchDomTree(element: Element, html: string) {
        const existing = new Map(list.children.map((node) => [node.key, node]))
        for (const node of list.children.splice(0)) node.parentElement = null
        for (const [, key = ''] of html.matchAll(/data-livecell-key="([^"]+)"/g)) {
          const node = existing.get(key) ?? new FakeNode(key)
          delete node.dataset.state
          list.insertBefore(node, null)
        }
        return element
      },
    },
  })
  return { root: fake<Element>(root), list, nodes, first: defined(nodes[0], '第一条通知'), second: defined(nodes[1], '第二条通知') }
}

const only = (...keys: string[]) => `<div id="lc-livecell-notifications"><section>${keys.map((key) => `<div data-livecell-key="notification:${key}"></div>`).join('')}</section></div>`

it('服务端移除的通知先在原位离场，动画结束后摘除', () => {
  const { root, list, first, second } = notificationsPage('0.2s')
  const hooks = new KxedHooks()
  hooks.morph('livecell-notifications', root, only('b'))
  expect(list.children, '放回原来的位置').toStrictEqual([first, second])
  expect(first.dataset.state).toBe('leaving')
  expect(first.style.height, '收起从量到的高度开始').toBe('48px')
  defined(first.animations[0], '离场动画').currentTime = 120
  hooks.morph('livecell-notifications', root, only('b'))
  expect(list.children, '第二次 morph 只保留一份离场节点').toStrictEqual([first, second])
  expect(first.animations[0]?.currentTime, '淡出从第二次 morph 时的进度接着走').toBe(120)
  first.fire('animationend', new FakeNode())
  expect(first.isConnected, '子节点的动画结束不算通知结束').toBe(true)
  first.fire('animationend')
  expect(list.children).toStrictEqual([second])
})

it('动画时长为零时移除的通知立即消失，回来的 key 之后不会被移除', () => {
  const still = notificationsPage('0s')
  new KxedHooks().morph('livecell-notifications', still.root, only('b'))
  expect(still.list.children).toStrictEqual([still.second])

  const back = notificationsPage('0.2s')
  const hooks = new KxedHooks()
  hooks.morph('livecell-notifications', back.root, only('b'))
  expect(back.first.dataset.state).toBe('leaving')
  hooks.morph('livecell-notifications', back.root, only('a', 'b'))
  expect(back.first.dataset.state).toBe(undefined)
  back.first.fire('animationend')
  expect(back.list.children).toStrictEqual([back.first, back.second])
})

it('离场中的通知保持原有顺序，并排在顶替它位置的通知上面', () => {
  const arriving = notificationsPage('0.2s')
  new KxedHooks().morph('livecell-notifications', arriving.root, only('c', 'b'))
  expect(arriving.list.children.map((node) => node.key)).toStrictEqual(['notification:a', 'notification:c', 'notification:b'])

  const run = notificationsPage('0.2s', ['a', 'b', 'd'])
  new KxedHooks().morph('livecell-notifications', run.root, only('d'))
  expect(run.list.children).toStrictEqual(run.nodes)
  expect(run.nodes.map((node) => node.dataset.state)).toStrictEqual(['leaving', 'leaving', undefined])
})

it('服务端 morph 通知区后，栈里的 runtime 通知会放回去', () => {
  const { root, list, first, second } = notificationsPage('0.2s')
  list.stack = true
  const notice = new FakeNode()
  notice.runtime = true
  list.append(notice)
  new KxedHooks().morph('livecell-notifications', root, only('a', 'b'))
  expect(list.children).toStrictEqual([first, second, notice])
  expect(notice.dataset.state, 'runtime 通知不进入离场').toBe(undefined)
})

it('morph 其他目标时不扫描离场通知', () => {
  const { root, list, first, second } = notificationsPage('0.2s')
  new KxedHooks().morph('page-a', root, only('b'))
  expect(list.children).toStrictEqual([second])
  expect(first.dataset.state).toBe(undefined)
})

it('core 钩子总是先于按优先级排序的扩展钩子执行', () => {
  const order: string[] = []
  vi.stubGlobal('CustomEvent', FakeEvent)
  vi.stubGlobal('window', { dispatchEvent: () => true })

  const hooks = new KxedHooks()
  hooks.hook('message.received', () => order.push('normal'))
  hooks.hook('message.received', () => order.push('high'), { priority: 100 })
  hooks.core('message.received', () => order.push('core'))
  hooks.hook('message.received', () => order.push('low'), { priority: -100 })
  hooks.emit('message.received')

  expect(order).toStrictEqual(['core', 'high', 'normal', 'low'])
})

it('morph 的 key 保留同一区域，换掉另一个页面的区域', () => {
  let options: DomPatchOptions | undefined
  vi.stubGlobal('CustomEvent', FakeEvent)
  vi.stubGlobal('window', {
    dispatchEvent: () => true,
    Kxed: {
      patchDomTree(element: Element, _html: string, value: DomPatchOptions) {
        options = value
        return element
      },
    },
  })

  new KxedHooks().morph('page-a', fake<Element>({}), '<main id="lc-page-b"></main>')

  const element = (attributes: Record<string, string>, id = '') => fake<Element>({ id, getAttribute: (name: string) => attributes[name] || null })
  const elementKey = defined(defined<DomPatchOptions | undefined>(options, '补丁选项').key, 'key 函数')
  expect(elementKey(element({ 'data-kx-key': 'kx:1', 'data-livecell-key': 'row:1' }, 'lc-region'))).toBe('kx:1')
  expect(elementKey(element({ 'data-livecell-key': 'row:1', 'data-livecell-id': 'region' }, 'lc-region'))).toBe('row:1')
  expect(elementKey(element({ 'data-livecell-id': 'page-a' }, 'lc-page-a'))).toBe('page-a')
  expect(elementKey(element({}, 'control'))).toBe('control')
  expect(elementKey(element({}))).toBe(null)
})
