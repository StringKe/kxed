import { expect, it, vi } from 'vite-plus/test'
import { fieldValue } from '#runtime/dom/field-value'
import { KxedInteractions, type KxedInteractionHost } from '../interactions'
import { defined } from '#tests/defined'
import { fake } from '#tests/fake'

type Dataset = Record<string, string | undefined>
type Listeners = Map<string, (event: object) => void>

interface SelectOption {
  selected: boolean
  value: string
}

interface Timers {
  setTimeout: (callback: () => void, delay?: number) => unknown
  clearTimeout: (id: number) => void
}

const on = (listeners: Listeners, name: string) => defined(listeners.get(name), `${name} 监听`)
const host = fake<KxedInteractionHost>
const valueOf = (control: FakeInput | FakeSelect) => fieldValue(fake<HTMLInputElement>(control))

class FakeInput {
  dataset: Dataset
  nodeType = 1
  tagName = 'INPUT'
  type = 'checkbox'
  value: string
  checked: boolean
  wrapper: { querySelectorAll: () => FakeInput[] } | null = null

  constructor(model: string, value: string, checked: boolean) {
    this.dataset = { livecellModel: model, livecellValue: 'array' }
    this.value = value
    this.checked = checked
  }

  closest() {
    return this.wrapper
  }
}

class FakeSelect {
  dataset: Dataset = { livecellModel: 'field:countries', livecellValue: 'array' }
  nodeType = 1
  tagName = 'SELECT'
  options: SelectOption[]
  value = ''

  constructor(options: SelectOption[]) {
    this.options = options
  }
}

class FakeTextarea {}

it('复选框组与多选下拉的 model 值保持为数组', () => {
  vi.stubGlobal('HTMLInputElement', FakeInput)
  vi.stubGlobal('HTMLSelectElement', FakeSelect)
  vi.stubGlobal('HTMLTextAreaElement', FakeTextarea)
  const first = new FakeInput('field:roles', 'admin', true)
  const second = new FakeInput('field:roles', 'editor', false)
  const third = new FakeInput('field:other', 'ignored', true)
  const wrapper = { querySelectorAll: () => [first, second, third] }
  first.wrapper = wrapper
  second.wrapper = wrapper
  third.wrapper = wrapper
  const tags = new FakeInput('field:tags', 'rust | alpine |  | livecell', false)
  tags.dataset['livecellValue'] = 'tags'
  tags.dataset['livecellSeparator'] = '|'

  expect(valueOf(first)).toStrictEqual(['admin'])
  expect(valueOf(tags)).toStrictEqual(['rust', 'alpine', 'livecell'])
  tags.value = 'rust | alpine | rust'
  expect(valueOf(tags)).toStrictEqual(['rust', 'alpine', 'rust'])
  tags.dataset['livecellUnique'] = ''
  expect(valueOf(tags)).toStrictEqual(['rust', 'alpine'])
  expect(
    valueOf(
      new FakeSelect([
        { selected: true, value: 'ae' },
        { selected: false, value: 'us' },
        { selected: true, value: 'gb' },
      ]),
    ),
  ).toStrictEqual(['ae', 'gb'])
})

it('委托动作发送结构化的 params 与 metadata，不做原生提交', () => {
  const listeners: Listeners = new Map()
  const calls: unknown[][] = []
  const errors: unknown[] = []
  installInteractionGlobals(listeners, errors)
  const action = new FakeElement({
    livecellClick: 'loadUserView',
    livecellParams: '[142,{"tableFilters":{"country":{"values":["us","ca"]}}}]',
    livecellMetadata: '{"source":"toolbar"}',
  })
  const child = new FakeElement({}, action)
  new KxedInteractions(host({ call: (...values: unknown[]) => (calls.push(values), Promise.resolve()) })).start()

  const event = clickEvent(child)
  on(listeners, 'click')(event)

  expect(event.prevented).toBe(1)
  expect(calls.length).toBe(1)
  expect(calls[0]?.[0]).toBe('loadUserView')
  expect(calls[0]?.[1]).toBe(action)
  expect(calls[0]?.[2]).toStrictEqual([142, { tableFilters: { country: { values: ['us', 'ca'] } } }])
  expect(calls[0]?.[3]).toStrictEqual({ source: 'toolbar' })
  expect(errors.length).toBe(0)

  action.dataset['livecellParams'] = '{"not":"an array"}'
  on(listeners, 'click')(clickEvent(action))
  expect(calls.length).toBe(1)
  expect((errors[0] as Error).message).toMatch(/Invalid Livecell action arguments/)
})

it('model 委托支持 change、focus、blur 与 debounce，并丢弃过期页面的任务', () => {
  const listeners: Listeners = new Map()
  const errors: unknown[] = []
  const timers = new Map<number, () => void>()
  const delays = new Map<number, number | undefined>()
  const cleared: number[] = []
  const updates: unknown[][] = []
  let sequence = 0
  let page = 'page-a'
  installInteractionGlobals(listeners, errors, {
    setTimeout(callback, delay) {
      const id = ++sequence
      timers.set(id, callback)
      delays.set(id, delay)
      return id
    },
    clearTimeout(id) {
      cleared.push(id)
      timers.delete(id)
    },
  })
  const interactions = new KxedInteractions(
    host({
      currentPage: () => page,
      update: (...values: unknown[]) => (updates.push(values), Promise.resolve()),
    }),
  )
  interactions.start()
  const input = new EventInput({ livecellModel: 'field:name', livecellEvents: 'change, focus, blur', livecellDebounce: '200' })
  input.value = 'Alice'

  on(listeners, 'input')({ target: input })
  expect(timers.size).toBe(0)
  on(listeners, 'change')({ target: input })
  expect([...delays.values()]).toStrictEqual([200])
  runOnlyTimer(timers)
  expect(updates[0]).toStrictEqual(['page-a', 'field:name', 'Alice', input])

  on(listeners, 'focusin')({ target: input })
  on(listeners, 'focusout')({ target: input })
  expect(cleared.length).toBe(1)
  runOnlyTimer(timers)
  expect(updates.length).toBe(2)

  on(listeners, 'change')({ target: input })
  page = 'page-b'
  runOnlyTimer(timers)
  expect(updates.length).toBe(2)

  page = 'page-a'
  on(listeners, 'change')({ target: input })
  interactions.clear()
  expect(timers.size).toBe(0)
  expect(errors.length).toBe(0)
})

it('带修饰键的点击与外部链接不拦截导航，交给浏览器', () => {
  const listeners: Listeners = new Map()
  const errors: unknown[] = []
  const navigations: string[] = []
  installInteractionGlobals(listeners, errors)
  const page = new FakeElement({ livecellPage: 'page-a' })
  const link = new FakeElement({ livecellNavigate: '' }, page)
  link.href = 'http://example.test/b?tab=details'
  link.download = ''
  link.target = ''
  new KxedInteractions(host({ navigate: (url: string) => (navigations.push(url), Promise.resolve()) })).start()

  // 没有 page root 的宿主页面（Fly 导入页）没有页面连接，链接交给浏览器整页跳转。
  const detached = clickEvent(link)
  on(listeners, 'click')(detached)
  expect(detached.prevented).toBe(0)
  expect(navigations).toStrictEqual([])

  Object.assign(document, { pageRoot: page })
  const ordinary = clickEvent(link)
  on(listeners, 'click')(ordinary)
  expect(ordinary.prevented).toBe(1)
  expect(navigations).toStrictEqual(['/b?tab=details'])

  const shifted = clickEvent(link, { shiftKey: true })
  on(listeners, 'click')(shifted)
  link.dataset['kxedMultiSortUrl'] = '/b?sort=first,second'
  for (const modifiers of [{}, { ctrlKey: true }, { metaKey: true }, { altKey: true }, { button: 1 }]) {
    const event = clickEvent(link, { shiftKey: true, ...modifiers })
    on(listeners, 'click')(event)
    expect(event.prevented).toBe(Object.keys(modifiers).length === 0 ? 1 : 0)
  }
  link.href = 'https://outside.example/b'
  const external = clickEvent(link)
  on(listeners, 'click')(external)
  expect(shifted.prevented).toBe(0)
  expect(external.prevented).toBe(0)
  expect(navigations).toStrictEqual(['/b?tab=details', '/b?sort=first,second'])
  expect(errors.length).toBe(0)
})

it('多列排序链接响应 Shift+点击与 Shift+Enter，detached 时在同一窗口跳转', () => {
  const listeners: Listeners = new Map()
  const errors: unknown[] = []
  const navigations: string[] = []
  const assigned: string[] = []
  installInteractionGlobals(listeners, errors)
  Object.assign(window.location, { assign: (url: string) => assigned.push(url) })
  const page = new FakeElement({ livecellPage: 'page-a' })
  const sortLink = new FakeElement({ livecellNavigate: '', kxedMultiSortUrl: '/items?sort=created_at:desc,name:asc' }, page)
  sortLink.href = 'http://example.test/items?sort=name&dir=asc'
  sortLink.download = ''
  sortLink.target = ''
  const plainLink = new FakeElement({ livecellNavigate: '' }, page)
  plainLink.href = 'http://example.test/items?sort=name&dir=asc'
  plainLink.download = ''
  plainLink.target = ''
  new KxedInteractions(host({ navigate: (url: string) => (navigations.push(url), Promise.resolve()) })).start()

  Object.assign(document, { pageRoot: page })
  const shiftClick = clickEvent(sortLink, { shiftKey: true })
  on(listeners, 'click')(shiftClick)
  expect(shiftClick.prevented).toBe(1)
  expect(navigations).toStrictEqual(['/items?sort=created_at:desc,name:asc'])

  const shiftEnter = keyEvent(sortLink, { key: 'Enter', shiftKey: true })
  on(listeners, 'keydown')(shiftEnter)
  expect(shiftEnter.prevented).toBe(1)
  expect(navigations).toStrictEqual(['/items?sort=created_at:desc,name:asc', '/items?sort=created_at:desc,name:asc'])

  // 普通链接、无 Shift、重复按键或已被 confirmLeave 阻止的事件不触发多列排序键盘导航。
  const plainShiftEnter = keyEvent(plainLink, { key: 'Enter', shiftKey: true })
  const enterOnly = keyEvent(sortLink, { key: 'Enter', shiftKey: false })
  const repeated = keyEvent(sortLink, { key: 'Enter', shiftKey: true, repeat: true })
  const blocked = keyEvent(sortLink, { key: 'Enter', shiftKey: true, defaultPrevented: true })
  for (const ev of [plainShiftEnter, enterOnly, repeated, blocked]) on(listeners, 'keydown')(ev)
  expect(plainShiftEnter.prevented).toBe(0)
  expect(enterOnly.prevented).toBe(0)
  expect(repeated.prevented).toBe(0)
  expect(navigations.length).toBe(2)

  // detached 首屏或无 page root 时，多列排序链接仍阻止新窗口并同窗跳到 multi-sort 地址。
  page.dataset['livecellDetached'] = ''
  const detachedClick = clickEvent(sortLink, { shiftKey: true })
  on(listeners, 'click')(detachedClick)
  expect(detachedClick.prevented).toBe(1)
  expect(assigned).toStrictEqual(['http://example.test/items?sort=created_at:desc,name:asc'])

  Object.assign(document, { pageRoot: null })
  const detachedEnter = keyEvent(sortLink, { key: 'Enter', shiftKey: true })
  on(listeners, 'keydown')(detachedEnter)
  expect(detachedEnter.prevented).toBe(1)
  expect(assigned).toStrictEqual(['http://example.test/items?sort=created_at:desc,name:asc', 'http://example.test/items?sort=created_at:desc,name:asc'])

  const detachedPlain = clickEvent(plainLink, { shiftKey: true })
  on(listeners, 'click')(detachedPlain)
  expect(detachedPlain.prevented).toBe(0)
  expect(assigned.length).toBe(2)
  expect(errors.length).toBe(0)
})

it('拦截表单提交并调用表单动作，不做原生导航', () => {
  const listeners: Listeners = new Map()
  const calls: unknown[][] = []
  const errors: unknown[] = []
  installInteractionGlobals(listeners, errors)
  const form = new FakeElement({ livecellSubmit: 'save', livecellParams: '[1]', livecellMetadata: '{"source":"form"}' })
  new KxedInteractions(host({ call: (...values: unknown[]) => (calls.push(values), Promise.resolve()) })).start()
  const event = clickEvent(form)
  on(listeners, 'submit')(event)
  expect(event.prevented).toBe(1)
  expect(calls[0]?.[0]).toBe('save')
  expect(calls[0]?.[2]).toStrictEqual([1])
  expect(calls[0]?.[3]).toStrictEqual({ source: 'form' })
  expect(errors.length).toBe(0)
})

it('忙碌按钮上的点击直接吞掉，不依赖 disabled 属性', () => {
  const listeners: Listeners = new Map()
  const calls: unknown[][] = []
  const errors: unknown[] = []
  installInteractionGlobals(listeners, errors)
  new KxedInteractions(host({ call: (...values: unknown[]) => (calls.push(values), Promise.resolve()) })).start()
  const button = new FakeElement({ livecellClick: 'save', kxedBusy: 'true' })
  button.disabled = false

  const busy = clickEvent(new FakeElement({}, button))
  on(listeners, 'click')(busy)
  expect(busy.prevented).toBe(1)
  expect(calls.length).toBe(0)
  expect(button.disabled).toBe(false)

  button.dataset['kxedBusy'] = 'false'
  on(listeners, 'click')(clickEvent(button))
  expect(calls.length).toBe(1)
  expect(calls[0]?.[0]).toBe('save')
  expect(errors.length).toBe(0)
})

it('忙碌表单的提交直接吞掉', () => {
  const listeners: Listeners = new Map()
  const calls: unknown[][] = []
  installInteractionGlobals(listeners, [])
  new KxedInteractions(host({ call: (...values: unknown[]) => (calls.push(values), Promise.resolve()) })).start()
  const form = new FakeElement({ livecellSubmit: 'save', kxedBusy: 'true' })
  const event = clickEvent(form)
  on(listeners, 'submit')(event)
  expect(event.prevented).toBe(1)
  expect(calls.length).toBe(0)
})

it('点击时把待发的 model 更新并入同一个动作', () => {
  const listeners: Listeners = new Map()
  const errors: unknown[] = []
  const calls: unknown[][] = []
  const updates: unknown[][] = []
  const timers = new Map<number, () => void>()
  let sequence = 0
  installInteractionGlobals(listeners, errors, {
    setTimeout(callback) {
      const id = ++sequence
      timers.set(id, callback)
      return id
    },
    clearTimeout(id) {
      timers.delete(id)
    },
  })
  new KxedInteractions(
    host({
      currentPage: () => 'page-a',
      call: (...values: unknown[]) => (calls.push(values), Promise.resolve()),
      update: (...values: unknown[]) => (updates.push(values), Promise.resolve()),
    }),
  ).start()
  const input = new EventInput({ livecellModel: 'field:role', livecellDebounce: '200' })
  input.value = 'engineer'
  on(listeners, 'input')({ target: input })
  expect(timers.size).toBe(1)
  on(listeners, 'click')(clickEvent(new FakeElement({ livecellClick: '$field.next', livecellParams: '["onboarding"]' })))
  expect(timers.size).toBe(0)
  expect(updates.length).toBe(0)
  expect(calls.length).toBe(1)
  expect(calls[0]?.[0]).toBe('$field.next')
  expect(calls[0]?.[4]).toStrictEqual([{ path: 'field:role', value: 'engineer' }])
  expect(errors.length).toBe(0)
})

class FakeElement {
  dataset: Dataset
  parentElement: FakeElement | null
  isConnected = true
  declare href?: string
  declare download?: string
  declare target?: string
  declare disabled?: boolean

  constructor(dataset: Dataset = {}, parentElement: FakeElement | null = null) {
    this.dataset = dataset
    this.parentElement = parentElement
  }

  closest(selector: string) {
    let element: FakeElement | null = this
    while (element) {
      if (selector === '[data-livecell-page]' && Object.hasOwn(element.dataset, 'livecellPage')) return element
      if (selector === '[data-livecell-navigate]' && Object.hasOwn(element.dataset, 'livecellNavigate')) return element
      if (selector === '[data-livecell-click]' && Object.hasOwn(element.dataset, 'livecellClick')) return element
      if (selector === 'form[data-livecell-submit]' && Object.hasOwn(element.dataset, 'livecellSubmit')) return element
      if (selector === '[data-livecell-model]' && Object.hasOwn(element.dataset, 'livecellModel')) return element
      element = element.parentElement
    }
    return null
  }
}

class EventInput extends FakeElement {
  nodeType = 1
  tagName = 'INPUT'
  checked = false
  type = 'text'
  value = ''
}

function installInteractionGlobals(listeners: Listeners, errors: unknown[], timers: Timers = { setTimeout, clearTimeout }) {
  vi.stubGlobal('Element', FakeElement)
  vi.stubGlobal('HTMLElement', FakeElement)
  vi.stubGlobal('HTMLInputElement', EventInput)
  vi.stubGlobal('HTMLSelectElement', class {})
  vi.stubGlobal('HTMLTextAreaElement', class {})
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
  const doc = {
    pageRoot: null as FakeElement | null,
    addEventListener: (name: string, handler: (event: object) => void) => listeners.set(name, handler),
    querySelector: (selector: string): FakeElement | null => (selector === '[data-livecell-page]' ? doc.pageRoot : null),
  }
  vi.stubGlobal('document', doc)
  vi.stubGlobal('window', {
    location: { href: 'http://example.test/a', origin: 'http://example.test' },
    dispatchEvent(event: { type: string; detail: unknown }) {
      if (event.type === 'livecell:error') errors.push(event.detail)
      return true
    },
    setTimeout: timers.setTimeout,
    clearTimeout: timers.clearTimeout,
  })
}

function clickEvent(target: FakeElement, overrides: object = {}) {
  return {
    target,
    button: 0,
    metaKey: false,
    ctrlKey: false,
    shiftKey: false,
    altKey: false,
    defaultPrevented: false,
    prevented: 0,
    preventDefault() {
      this.defaultPrevented = true
      this.prevented += 1
    },
    ...overrides,
  }
}

function keyEvent(target: FakeElement, overrides: object = {}) {
  return {
    target,
    key: 'Enter',
    metaKey: false,
    ctrlKey: false,
    shiftKey: false,
    altKey: false,
    repeat: false,
    defaultPrevented: false,
    prevented: 0,
    preventDefault() {
      this.defaultPrevented = true
      this.prevented += 1
    },
    ...overrides,
  }
}

function runOnlyTimer(timers: Map<number, () => void>) {
  expect(timers.size).toBe(1)
  const [id, callback] = defined(timers.entries().next().value, '计时器')
  timers.delete(id)
  callback()
}
