import { afterEach, expect, it, vi } from 'vite-plus/test'
import { FullPageNavFeedback } from '../nav-feedback'
import { KxedHooks } from '#runtime/behavior/hooks'

type Listeners = Map<string, ((event: object) => void)[]>

class FakeNode {
  tagName: string
  attributes: Map<string, string>
  children: FakeNode[] = []
  isConnected = true
  style = { removeProperty() {} }
  offsetWidth = 0
  parent: FakeNode | null = null
  declare className?: string
  declare href?: string
  declare target?: string
  declare download?: string

  constructor(tag = 'div', attributes: Record<string, string> = {}) {
    this.tagName = tag.toUpperCase()
    this.attributes = new Map(Object.entries(attributes))
  }

  getAttribute(name: string) {
    return this.attributes.get(name) ?? null
  }

  hasAttribute(name: string) {
    return this.attributes.has(name)
  }

  setAttribute(name: string, value: string) {
    this.attributes.set(name, value)
  }

  removeAttribute(name: string) {
    this.attributes.delete(name)
  }

  closest(selector: string): FakeNode | null {
    if (selector === 'a[href]' && this.tagName === 'A' && this.attributes.has('href')) return this
    return this.parent?.closest(selector) ?? null
  }

  appendChild(child: FakeNode) {
    this.children.push(child)
    child.parent = this
  }

  querySelectorAll(selector: string) {
    if (selector === '.kxed-route-progress:not([data-done])') {
      return this.children.filter((child) => child.className === 'kxed-route-progress' && !child.hasAttribute('data-done'))
    }
    return []
  }
  remove() {
    if (!this.parent) return
    this.parent.children = this.parent.children.filter((child) => child !== this)
    this.isConnected = false
  }
}

function setup() {
  const docListeners: Listeners = new Map()
  const winListeners: Listeners = new Map()
  const timers = new Map<number, { callback: () => void; delay: number }>()
  let timerId = 0
  const body = new FakeNode('body')
  vi.stubGlobal('Element', FakeNode)
  vi.stubGlobal(
    'CustomEvent',
    class {
      type: string
      detail: unknown

      constructor(type: string, options: { detail?: unknown } = {}) {
        this.type = type
        this.detail = options.detail
      }
    },
  )
  vi.stubGlobal('document', {
    body,
    documentElement: new FakeNode('html'),
    createElement: (tag: string) => new FakeNode(tag),
    addEventListener: (name: string, handler: (event: object) => void) => docListeners.set(name, [...(docListeners.get(name) ?? []), handler]),
  })
  vi.stubGlobal('window', {
    location: { href: 'http://example.test/admin/users', origin: 'http://example.test', pathname: '/admin/users', search: '' },
    getComputedStyle: () => ({ getPropertyValue: () => '0s', transform: 'none' }),
    addEventListener: (name: string, handler: (event: object) => void) => winListeners.set(name, [...(winListeners.get(name) ?? []), handler]),
    dispatchEvent: () => true,
    setTimeout(callback: () => void, delay: number) {
      const id = ++timerId
      timers.set(id, { callback, delay })
      return id
    },
    clearTimeout(id: number) {
      timers.delete(id)
    },
  })
  const hooks = new KxedHooks()
  const feedback = new FullPageNavFeedback(hooks)
  feedback.start(true)
  const click = (target: FakeNode, overrides: object = {}) => {
    const event = { target, button: 0, metaKey: false, ctrlKey: false, shiftKey: false, altKey: false, defaultPrevented: false, ...overrides }
    for (const handler of docListeners.get('click') ?? []) handler(event)
  }
  const fireWindow = (name: string, event = {}) => {
    for (const handler of winListeners.get(name) ?? []) handler(event)
  }
  const anchor = (href: string, attrs: Record<string, string> = {}, props: object = {}) => {
    const node = new FakeNode('a', { href, ...attrs })
    node.href = new URL(href, window.location.href).href
    node.target = attrs['target'] ?? ''
    node.download = attrs['download'] ?? ''
    return Object.assign(node, props)
  }
  return { body, hooks, timers, click, fireWindow, anchor }
}

afterEach(() => {
  Reflect.deleteProperty(globalThis, 'Element')
  Reflect.deleteProperty(globalThis, 'document')
  Reflect.deleteProperty(globalThis, 'window')
})

it('普通的同源链接点击后立即显示进度条并标记链接加载中，pageshow 或 page.changed 时复位', () => {
  const { body, hooks, click, fireWindow, anchor } = setup()
  const link = anchor('/account/profile')
  click(link)
  expect(body.children.length).toBe(1)
  expect(body.children[0]?.className).toBe('kxed-route-progress')
  expect(link.getAttribute('data-kxed-nav-loading')).toBe('true')
  expect(link.getAttribute('aria-busy')).toBe('true')

  fireWindow('pageshow', { persisted: true })
  expect(body.children.length).toBe(0)
  expect(link.getAttribute('data-kxed-nav-loading')).toBe(null)
  expect(link.getAttribute('aria-busy')).toBe(null)

  const second = anchor('/admin/audit-logs')
  click(second)
  expect(body.children.length).toBe(1)
  expect(second.getAttribute('data-kxed-nav-loading')).toBe('true')
  hooks.emit('page.changed', { from: 'a', to: 'b' })
  expect(body.children.length).toBe(0)
  expect(second.getAttribute('data-kxed-nav-loading')).toBe(null)
  expect(second.getAttribute('aria-busy')).toBe(null)
})

it('不会整页跳转或被拦截的链接点击，不显示整页跳转反馈', () => {
  const { body, click, anchor } = setup()
  const cases: [FakeNode, object][] = [
    [anchor('/account/profile', { target: '_blank' }), {}],
    [anchor('/export.csv', { download: '' }), {}],
    [anchor('/account/profile'), { metaKey: true }],
    [anchor('/account/profile'), { ctrlKey: true }],
    [anchor('/account/profile'), { shiftKey: true }],
    [anchor('/account/profile'), { altKey: true }],
    [anchor('/account/profile'), { button: 1 }],
    [anchor('#section-1'), {}],
    [anchor('/admin/users#details'), {}],
    [anchor('https://external.example/docs'), {}],
    [anchor('/account/profile'), { defaultPrevented: true }],
  ]
  for (const [link, eventOverrides] of cases) {
    click(link, eventOverrides)
    expect(body.children.length, `${link.getAttribute('href')} 不应出现进度条`).toBe(0)
    expect(link.getAttribute('data-kxed-nav-loading')).toBe(null)
  }
})

it('点第二个链接时清掉第一个的加载状态，进度条不叠加', () => {
  const { body, click, anchor } = setup()
  const first = anchor('/admin/users')
  const second = anchor('/admin/audit-logs')
  click(first)
  click(second)
  expect(body.children.length).toBe(1)
  expect(first.getAttribute('data-kxed-nav-loading')).toBe(null)
  expect(first.getAttribute('aria-busy')).toBe(null)
  expect(second.getAttribute('data-kxed-nav-loading')).toBe('true')
  expect(second.getAttribute('aria-busy')).toBe('true')
})
