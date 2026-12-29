import { afterEach, expect, it, vi } from 'vite-plus/test'
import { fake } from '#tests/fake'
import type { KxedBrowser, KxedDirectiveHandler, KxedDispose, KxedHookHandler } from '#runtime/behavior/contract'
import { activeIndex, anchorPlugin, markActive, scrollTop } from '../anchor'

class FakeElement {
  tagName: string
  attributes: Record<string, string>
  children: FakeElement[] = []
  parent: FakeElement | null = null
  top: number
  tabIndex = -1
  focus = vi.fn<(options?: FocusOptions) => void>()

  constructor(tagName: string, attributes: Record<string, string> = {}, top = 0) {
    this.tagName = tagName
    this.attributes = { ...attributes }
    this.top = top
  }
  append(child: FakeElement) {
    child.parent = this
    this.children.push(child)
    return child
  }
  getAttribute(name: string) {
    return this.attributes[name] ?? null
  }
  setAttribute(name: string, value: unknown) {
    this.attributes[name] = String(value)
  }
  removeAttribute(name: string) {
    delete this.attributes[name]
  }
  matches(selector: string) {
    const [, name, value] = selector.match(/^\[([\w-]+)(?:="([^"]*)")?\]$/) ?? []
    if (!name) return false
    return value === undefined ? name in this.attributes : this.attributes[name] === value
  }
  closest(selector: string) {
    for (let element: FakeElement | null = this; element; element = element.parent) if (element.matches(selector)) return element
    return null
  }
  descendants(): FakeElement[] {
    return this.children.flatMap((child) => [child, ...child.descendants()])
  }
  querySelectorAll(selector: string) {
    return this.descendants().filter((element) => element.matches(selector))
  }
  getBoundingClientRect() {
    return { top: this.top }
  }
}

class FakeObserver {
  static instances: FakeObserver[] = []
  callback: (entries: IntersectionObserverEntry[]) => void
  options: IntersectionObserverInit
  targets: FakeElement[] = []
  disconnected = false

  constructor(callback: (entries: IntersectionObserverEntry[]) => void, options: IntersectionObserverInit) {
    this.callback = callback
    this.options = options
    FakeObserver.instances.push(this)
  }
  observe(target: FakeElement) {
    this.targets.push(target)
  }
  disconnect() {
    this.disconnected = true
  }
}

function link(list: FakeElement, id: string, depth = '0') {
  const item = list.append(new FakeElement('LI', { 'data-depth': depth }))
  return item.append(new FakeElement('A', { href: '#' + encodeURIComponent(id), 'data-kxed-anchor-target': id }))
}

function mount({ reduced = false, scrollY = 1000, offset = '64' } = {}) {
  FakeObserver.instances = []
  const sections: Record<string, FakeElement> = { intro: new FakeElement('SECTION', {}, -400), usage: new FakeElement('SECTION', {}, 40), install: new FakeElement('SECTION', {}, 500) }
  const root = new FakeElement('NAV', { 'data-livecell-anchor': '', 'data-offset': offset })
  const list = root.append(new FakeElement('UL'))
  const links = { intro: link(list, 'intro'), usage: link(list, 'usage'), install: link(list, 'install', '1'), missing: link(list, 'elsewhere') }
  const roots = [root]
  const scrollTo = vi.fn<(options: ScrollToOptions) => void>()
  const replaceState = vi.fn<(state: unknown, unused: string, url: string) => void>()
  vi.stubGlobal('Element', FakeElement)
  vi.stubGlobal('IntersectionObserver', FakeObserver)
  vi.stubGlobal('document', {
    readyState: 'complete',
    scrollingElement: { scrollHeight: 5000 },
    getElementById: (id: string) => sections[id] ?? null,
    querySelectorAll: () => roots,
    addEventListener: vi.fn<() => void>(),
    removeEventListener: vi.fn<() => void>(),
  })
  vi.stubGlobal('window', { scrollY, innerHeight: 800, scrollTo, matchMedia: (query: string) => ({ matches: reduced && query === '(prefers-reduced-motion: reduce)' }) })
  vi.stubGlobal('history', { state: { page: 'p1' }, replaceState })
  let clickHandler: KxedDirectiveHandler
  let morphHandler: KxedHookHandler
  // setup 的返回类型含 void，这个插件总是返回注销函数，用例随后调用它。
  const dispose = anchorPlugin.setup(
    fake<KxedBrowser>({
      directive(name: string, events: string[], callback: KxedDirectiveHandler) {
        expect(name).toBe('anchor')
        expect(events).toStrictEqual(['click'])
        clickHandler = callback
        return () => {}
      },
      hook(name: string, callback: KxedHookHandler) {
        expect(name).toBe('morph.updated')
        morphHandler = callback
        return () => {}
      },
    }),
  ) as KxedDispose
  const click = (target: FakeElement, extra: { metaKey?: boolean; button?: number; defaultPrevented?: boolean } = {}) => {
    const event = { type: 'click', target, button: 0, defaultPrevented: false, preventDefault: vi.fn<() => void>(), ...extra }
    clickHandler(fake<HTMLElement>(root), fake<MouseEvent>(event), '')
    return event
  }
  return { root, sections, links, scrollTo, replaceState, click, morph: () => morphHandler({}), dispose }
}

const current = (links: Record<string, FakeElement>) => Object.keys(links).filter((key) => links[key].getAttribute('aria-current') === 'location')

afterEach(() => {
  vi.unstubAllGlobals()
})

it('当前小节是顶部已越过偏移线的最后一节', () => {
  expect(activeIndex([-500, -10, 300], 0, false)).toBe(1)
  expect(activeIndex([-500, 60, 300], 64, false)).toBe(1)
  expect(activeIndex([50, 300], 0, false)).toBe(-1)
  expect(activeIndex([-500, -10, 300], 0, true)).toBe(2)
  expect(activeIndex([], 0, true)).toBe(-1)
})

it('滚动目标扣除偏移量，且不为负数', () => {
  expect(scrollTop(200, 1000, 64)).toBe(1136)
  expect(scrollTop(-50, 10, 64)).toBe(0)
})

it('markActive 只让一个链接保留 aria-current', () => {
  const links = [new FakeElement('A', { 'aria-current': 'location' }), new FakeElement('A')]
  const elements = links.map((element) => fake<Element>(element))
  markActive(elements, elements[1])
  expect(links[0].getAttribute('aria-current')).toBe(null)
  expect(links[1].getAttribute('aria-current')).toBe('location')
  markActive(elements, null)
  expect(links[1].getAttribute('aria-current')).toBe(null)
})

it('滚动监听按偏移线观察存在的目标，交叉变化时更新高亮', () => {
  const { sections, links } = mount()
  expect(FakeObserver.instances.length).toBe(1)
  const observer = FakeObserver.instances[0]
  expect(observer.options.rootMargin).toBe('-64px 0px 0px 0px')
  expect(observer.targets).toStrictEqual([sections.intro, sections.usage, sections.install])
  observer.callback([])
  expect(current(links)).toStrictEqual(['usage'])
  sections.install.top = 10
  observer.callback([])
  expect(current(links)).toStrictEqual(['install'])
})

it('morph 后重建观察器，dispose 时释放', () => {
  const { morph, dispose } = mount()
  const first = FakeObserver.instances[0]
  morph()
  expect(first.disconnected).toBe(true)
  expect(FakeObserver.instances.length).toBe(2)
  dispose()
  expect(FakeObserver.instances[1].disconnected).toBe(true)
})

it('点击链接时越过偏移量平滑滚动，并记录片段', () => {
  const { links, sections, scrollTo, replaceState, click } = mount()
  const event = click(links.install)
  expect(event.preventDefault.mock.calls.length).toBe(1)
  expect(scrollTo.mock.calls[0][0]).toStrictEqual({ top: sections.install.top + 1000 - 64, behavior: 'smooth' })
  expect(replaceState.mock.calls[0]).toStrictEqual([{ page: 'p1' }, '', '#install'])
  expect(current(links)).toStrictEqual(['install'])
})

it('偏好减弱动效时直接跳转，不带动画', () => {
  const { links, scrollTo, click } = mount({ reduced: true })
  click(links.usage)
  expect(scrollTo.mock.calls[0][0].behavior).toBe('auto')
})

it('带修饰键的点击、已处理的点击与缺失目标交还给浏览器', () => {
  const { links, scrollTo, click } = mount()
  expect(click(links.usage, { metaKey: true }).preventDefault.mock.calls.length).toBe(0)
  expect(click(links.usage, { button: 1 }).preventDefault.mock.calls.length).toBe(0)
  expect(click(links.usage, { defaultPrevented: true }).preventDefault.mock.calls.length).toBe(0)
  expect(click(links.missing).preventDefault.mock.calls.length).toBe(0)
  expect(scrollTo.mock.calls.length).toBe(0)
})
