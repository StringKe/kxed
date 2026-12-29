import { afterEach, expect, it, vi } from 'vite-plus/test'
import { fake } from '#tests/fake'
import type { KxedBrowser, KxedDirectiveHandler, KxedDispose } from '#runtime/behavior/contract'
import { picker } from '../picker'
import { customSelectPlugin } from '../custom-select'
import { selectKeysPlugin } from '../select-keys'

interface FakeElementInit {
  attributes?: Record<string, string>
  dataset?: Record<string, string>
  classes?: string[]
  text?: string
}

class FakeElement {
  tag: string
  attributes: Record<string, string>
  dataset: Record<string, string>
  classes: Set<string>
  classList = { contains: (name: string) => this.classes.has(name) }
  textContent: string
  value: string
  disabled: boolean
  children: FakeElement[] = []
  parent: FakeElement | null = null
  events: { type: string; bubbles: boolean }[] = []
  focused = false
  scrolled = false
  rect = { left: 0, right: 120, width: 120 }

  constructor(tag: string, { attributes = {}, dataset = {}, classes = [], text = '' }: FakeElementInit = {}) {
    this.tag = tag
    this.attributes = { ...attributes }
    this.dataset = { ...dataset }
    this.classes = new Set(classes)
    this.textContent = text
    this.value = attributes.value ?? ''
    this.disabled = 'disabled' in attributes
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
    if (name === 'disabled') this.disabled = true
  }
  removeAttribute(name: string) {
    delete this.attributes[name]
    if (name === 'disabled') this.disabled = false
  }
  hasAttribute(name: string) {
    return name in this.attributes
  }
  matches(selector: string) {
    return selector.split(',').some((part) => this.matchesSingle(part.trim()))
  }
  matchesSingle(selector: string): boolean {
    let rest = selector
    if (rest.endsWith(':not(:disabled)')) {
      if (this.disabled) return false
      rest = rest.slice(0, -':not(:disabled)'.length)
    }
    const tagMatch = rest.match(/^[a-z]+/)
    if (tagMatch) {
      if (this.tag !== tagMatch[0]) return false
      rest = rest.slice(tagMatch[0].length)
    }
    const tokens: string[] = rest.match(/(\.[\w-]+|\[[\w-]+(?:="[^"]*")?\])/g) ?? []
    if (tokens.join('') !== rest) return false
    return tokens.every((token) => {
      if (token.startsWith('.')) return this.classes.has(token.slice(1))
      const [, name, value] = token.match(/^\[([\w-]+)(?:="([^"]*)")?\]$/) ?? []
      return value === undefined ? name in this.attributes : this.attributes[name] === value
    })
  }
  closest(selector: string): FakeElement | null {
    if (this.matches(selector)) return this
    return this.parent?.closest(selector) ?? null
  }
  contains(node: FakeElement | null): boolean {
    return node !== null && (node === this || this.contains(node.parent))
  }
  descendants(): FakeElement[] {
    return this.children.flatMap((child) => [child, ...child.descendants()])
  }
  querySelectorAll(selector: string) {
    return this.descendants().filter((node) => node.matches(selector))
  }
  querySelector(selector: string) {
    return this.querySelectorAll(selector)[0] ?? null
  }
  dispatchEvent(event: Event) {
    this.events.push({ type: event.type, bubbles: event.bubbles })
    return true
  }
  focus() {
    this.focused = true
    if ('document' in globalThis) Reflect.set(globalThis.document, 'activeElement', this)
  }
  scrollIntoView() {
    this.scrolled = true
  }
  getClientRects() {
    return [this.rect]
  }
  getBoundingClientRect() {
    return this.rect
  }
}

function buildSelect({ selected = '10', disabledInput = false } = {}) {
  const root = new FakeElement('div', {
    classes: ['kxed-select-panel', 'kxed-picker-root'],
    attributes: { 'data-livecell-custom-select': '' },
  })
  const inputAttrs: Record<string, string> = { type: 'hidden', 'data-kxed-select-input': '', value: selected }
  if (disabledInput) inputAttrs.disabled = ''
  const input = root.append(new FakeElement('input', { attributes: inputAttrs }))
  const trigger = root.append(new FakeElement('button', { classes: ['kxed-input', 'kxed-select-trigger'], attributes: { role: 'combobox' } }))
  const label = trigger.append(new FakeElement('span', { classes: ['kxed-select-trigger-text'], attributes: { 'data-kxed-select-label': '' }, text: `${selected} / page` }))
  const dropdown = root.append(new FakeElement('div', { classes: ['kxed-select-dropdown'] }))
  const list = dropdown.append(new FakeElement('div', { classes: ['kxed-select-list'], attributes: { role: 'listbox' } }))
  const makeOption = (value: string, text: string, extra: Record<string, string> = {}) =>
    list.append(
      new FakeElement('button', {
        classes: ['kxed-select-option'],
        attributes: { role: 'option', 'aria-selected': String(value === selected), ...extra },
        dataset: { kxedValue: value, kxedLabel: text },
        text,
      }),
    )
  const opt10 = makeOption('10', '10 / page')
  const opt20 = makeOption('20', '20 / page')
  const opt50 = makeOption('50', '50 / page', { disabled: '' })
  const opt100 = makeOption('100', '100 / page')
  return { root, input, trigger, label, dropdown, options: [opt10, opt20, opt50, opt100] }
}

function setupPlugin(scope: { open: boolean }) {
  vi.stubGlobal('Element', FakeElement)
  vi.stubGlobal('HTMLElement', FakeElement)
  vi.stubGlobal('window', { Alpine: { $data: () => scope } })
  let handler: KxedDirectiveHandler = () => {}
  // setup 的返回类型含 void，这个插件总是返回注销函数，用例随后调用它。
  const dispose = customSelectPlugin.setup(
    fake<KxedBrowser>({
      directive(name: string, events: string[], callback: KxedDirectiveHandler) {
        expect(name).toBe('custom-select')
        expect(events).toStrictEqual(['click'])
        handler = callback
        return () => {}
      },
    }),
  ) as KxedDispose
  return { click: (root: FakeElement, target: FakeElement) => handler(fake<HTMLElement>(root), fake<Event>({ target, defaultPrevented: false }), ''), dispose }
}

afterEach(() => {
  vi.unstubAllGlobals()
})

it('customSelectPlugin 选中后同步隐藏输入框、标签与 aria-selected，收起选择器并派发冒泡的 input 与 change', () => {
  const { root, input, label, options } = buildSelect({ selected: '10' })
  const inner = options[1].append(new FakeElement('span', { text: '20 / page' }))
  const scope = { open: true }
  const { click, dispose } = setupPlugin(scope)

  click(root, inner)
  expect(input.value).toBe('20')
  expect(label.textContent).toBe('20 / page')
  expect(options[0].getAttribute('aria-selected')).toBe('false')
  expect(options[1].getAttribute('aria-selected')).toBe('true')
  expect(scope.open).toBe(false)
  expect(input.events).toStrictEqual([
    { type: 'input', bubbles: true },
    { type: 'change', bubbles: true },
  ])
  dispose()
})

it('customSelectPlugin 忽略禁用选项与禁用的隐藏输入框', () => {
  const { root, input, label, options } = buildSelect({ selected: '10' })
  const scope = { open: true }
  const { click } = setupPlugin(scope)

  click(root, options[2])
  expect(input.value).toBe('10')
  expect(label.textContent).toBe('10 / page')
  expect(scope.open).toBe(true)
  expect(input.events).toStrictEqual([])

  const locked = buildSelect({ selected: '10', disabledInput: true })
  click(locked.root, locked.options[1])
  expect(locked.input.value).toBe('10')
  expect(locked.input.events).toStrictEqual([])
})

it('没有搜索框的 kxedPicker 打开时聚焦已选项或第一项，方向键移动，Escape 归还焦点', async () => {
  const { root, trigger, options } = buildSelect({ selected: '20' })
  vi.stubGlobal('Element', FakeElement)
  vi.stubGlobal('HTMLElement', FakeElement)
  vi.stubGlobal('HTMLInputElement', class {})
  vi.stubGlobal(
    'MutationObserver',
    class {
      observe() {}
      disconnect() {}
    },
  )
  let keydownListener: (event: object) => void = () => {}
  const doc = {
    activeElement: trigger,
    body: new FakeElement('body'),
    documentElement: { clientWidth: 1024 },
    addEventListener: (name: string, fn: (event: object) => void) => {
      if (name === 'keydown') keydownListener = fn
    },
    removeEventListener: () => {},
  }
  vi.stubGlobal('document', doc)

  // setup 的返回类型含 void，这个插件总是返回注销函数，用例结束时调用它。
  const disposeKeys = selectKeysPlugin.setup(fake<KxedBrowser>({})) as KxedDispose
  const watchers = new Map<string, (next: boolean) => void>()
  const component = Object.assign(picker(), {
    $el: root,
    $watch: (name: string, fn: (next: boolean) => void) => watchers.set(name, fn),
  })
  component.init()
  const setOpen = (next: boolean) => {
    component.open = next
    watchers.get('open')?.(next)
  }

  setOpen(true)
  await Promise.resolve()
  expect(doc.activeElement, '打开时自动聚焦已选项').toBe(options[1])

  const press = (key: string) => {
    let prevented = false
    keydownListener({ key, target: doc.activeElement, defaultPrevented: false, altKey: false, ctrlKey: false, metaKey: false, preventDefault: () => (prevented = true) })
    return prevented
  }
  expect(press('ArrowDown')).toBe(true)
  expect(doc.activeElement, '方向键跳过禁用项 50 落到 100').toBe(options[3])
  expect(press('Home')).toBe(true)
  expect(doc.activeElement).toBe(options[0])
  expect(press('End')).toBe(true)
  expect(doc.activeElement).toBe(options[3])

  let stopped = false
  component.escape(fake<KeyboardEvent>({ target: doc.activeElement, stopPropagation: () => (stopped = true), preventDefault: () => {} }))
  watchers.get('open')?.(component.open)
  expect(stopped).toBe(true)
  expect(component.open).toBe(false)
  expect(doc.activeElement, 'Escape 关闭后焦点归还触发器').toBe(trigger)

  // 无已选项时回退聚焦第一个可用选项。
  options[1].setAttribute('aria-selected', 'false')
  setOpen(true)
  await Promise.resolve()
  expect(doc.activeElement).toBe(options[0])
  disposeKeys()
})
