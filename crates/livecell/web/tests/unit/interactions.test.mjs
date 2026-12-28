import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { fieldValue } from '../../src/dom/field-value.ts'
import { KxedInteractions } from '../../src/dom/interactions.ts'

class FakeInput {
  constructor(model, value, checked) {
    this.dataset = { livecellModel: model, livecellValue: 'array' }
    this.nodeType = 1
    this.tagName = 'INPUT'
    this.type = 'checkbox'
    this.value = value
    this.checked = checked
    this.wrapper = null
  }

  closest() {
    return this.wrapper
  }
}

class FakeSelect {
  constructor(options) {
    this.dataset = { livecellModel: 'field:countries', livecellValue: 'array' }
    this.nodeType = 1
    this.tagName = 'SELECT'
    this.options = options
    this.value = ''
  }
}

class FakeTextarea {}

test('model values preserve checkbox groups and multiple selects as arrays', () => {
  globalThis.HTMLInputElement = FakeInput
  globalThis.HTMLSelectElement = FakeSelect
  globalThis.HTMLTextAreaElement = FakeTextarea
  const first = new FakeInput('field:roles', 'admin', true)
  const second = new FakeInput('field:roles', 'editor', false)
  const third = new FakeInput('field:other', 'ignored', true)
  const wrapper = { querySelectorAll: () => [first, second, third] }
  first.wrapper = wrapper
  second.wrapper = wrapper
  third.wrapper = wrapper
  const tags = new FakeInput('field:tags', 'rust | alpine |  | livecell', false)
  tags.dataset.livecellValue = 'tags'
  tags.dataset.livecellSeparator = '|'

  assert.deepEqual(fieldValue(first), ['admin'])
  assert.deepEqual(fieldValue(tags), ['rust', 'alpine', 'livecell'])
  tags.value = 'rust | alpine | rust'
  assert.deepEqual(fieldValue(tags), ['rust', 'alpine', 'rust'])
  tags.dataset.livecellUnique = ''
  assert.deepEqual(fieldValue(tags), ['rust', 'alpine'])
  assert.deepEqual(
    fieldValue(
      new FakeSelect([
        { selected: true, value: 'ae' },
        { selected: false, value: 'us' },
        { selected: true, value: 'gb' },
      ]),
    ),
    ['ae', 'gb'],
  )
})

test('delegated actions send structured params and metadata without native submission', () => {
  const listeners = new Map()
  const calls = []
  const errors = []
  installInteractionGlobals(listeners, errors)
  const action = new FakeElement({
    livecellClick: 'loadUserView',
    livecellParams: '[142,{"tableFilters":{"country":{"values":["us","ca"]}}}]',
    livecellMetadata: '{"source":"toolbar"}',
  })
  const child = new FakeElement({}, action)
  new KxedInteractions({ call: (...values) => (calls.push(values), Promise.resolve()) }).start()

  const event = clickEvent(child)
  listeners.get('click')(event)

  assert.equal(event.prevented, 1)
  assert.equal(calls.length, 1)
  assert.equal(calls[0][0], 'loadUserView')
  assert.equal(calls[0][1], action)
  assert.deepEqual(calls[0][2], [142, { tableFilters: { country: { values: ['us', 'ca'] } } }])
  assert.deepEqual(calls[0][3], { source: 'toolbar' })
  assert.equal(errors.length, 0)

  action.dataset.livecellParams = '{"not":"an array"}'
  listeners.get('click')(clickEvent(action))
  assert.equal(calls.length, 1)
  assert.match(errors[0].message, /Invalid Livecell action arguments/)
})

test('model delegation supports change focus blur debounce and drops stale page work', () => {
  const listeners = new Map()
  const errors = []
  const timers = new Map()
  const delays = new Map()
  const cleared = []
  const updates = []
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
  const host = {
    currentPage: () => page,
    update: (...values) => (updates.push(values), Promise.resolve()),
  }
  const interactions = new KxedInteractions(host)
  interactions.start()
  const input = new EventInput({ livecellModel: 'field:name', livecellEvents: 'change, focus, blur', livecellDebounce: '200' })
  input.value = 'Alice'

  listeners.get('input')({ target: input })
  assert.equal(timers.size, 0)
  listeners.get('change')({ target: input })
  assert.deepEqual([...delays.values()], [200])
  runOnlyTimer(timers)
  assert.deepEqual(updates[0], ['page-a', 'field:name', 'Alice', input])

  listeners.get('focusin')({ target: input })
  listeners.get('focusout')({ target: input })
  assert.equal(cleared.length, 1)
  runOnlyTimer(timers)
  assert.equal(updates.length, 2)

  listeners.get('change')({ target: input })
  page = 'page-b'
  runOnlyTimer(timers)
  assert.equal(updates.length, 2)

  page = 'page-a'
  listeners.get('change')({ target: input })
  interactions.clear()
  assert.equal(timers.size, 0)
  assert.equal(errors.length, 0)
})

test('navigation interception leaves modified and external links to the browser', () => {
  const listeners = new Map()
  const errors = []
  const navigations = []
  installInteractionGlobals(listeners, errors)
  const page = new FakeElement({ livecellPage: 'page-a' })
  const link = new FakeElement({ livecellNavigate: '' }, page)
  link.href = 'http://example.test/b?tab=details'
  link.download = ''
  link.target = ''
  new KxedInteractions({ navigate: (url) => (navigations.push(url), Promise.resolve()) }).start()

  // 没有 page root 的宿主页面（Fly 导入页）没有页面连接，链接交给浏览器整页跳转。
  const detached = clickEvent(link)
  listeners.get('click')(detached)
  assert.equal(detached.prevented, 0)
  assert.deepEqual(navigations, [])

  document.pageRoot = page
  const ordinary = clickEvent(link)
  listeners.get('click')(ordinary)
  assert.equal(ordinary.prevented, 1)
  assert.deepEqual(navigations, ['/b?tab=details'])

  const shifted = clickEvent(link, { shiftKey: true })
  listeners.get('click')(shifted)
  link.dataset.kxedMultiSortUrl = '/b?sort=first,second'
  for (const modifiers of [{}, { ctrlKey: true }, { metaKey: true }, { altKey: true }, { button: 1 }]) {
    const event = clickEvent(link, { shiftKey: true, ...modifiers })
    listeners.get('click')(event)
    assert.equal(event.prevented, Object.keys(modifiers).length === 0 ? 1 : 0)
  }
  link.href = 'https://outside.example/b'
  const external = clickEvent(link)
  listeners.get('click')(external)
  assert.equal(shifted.prevented, 0)
  assert.equal(external.prevented, 0)
  assert.deepEqual(navigations, ['/b?tab=details', '/b?sort=first,second'])
  assert.equal(errors.length, 0)
})

test('multi-sort links handle Shift+click, Shift+Enter, and detached fallback in the same window', () => {
  const listeners = new Map()
  const errors = []
  const navigations = []
  const assigned = []
  installInteractionGlobals(listeners, errors)
  window.location.assign = (url) => assigned.push(url)
  const page = new FakeElement({ livecellPage: 'page-a' })
  const sortLink = new FakeElement({ livecellNavigate: '', kxedMultiSortUrl: '/items?sort=created_at:desc,name:asc' }, page)
  sortLink.href = 'http://example.test/items?sort=name&dir=asc'
  sortLink.download = ''
  sortLink.target = ''
  const plainLink = new FakeElement({ livecellNavigate: '' }, page)
  plainLink.href = 'http://example.test/items?sort=name&dir=asc'
  plainLink.download = ''
  plainLink.target = ''
  new KxedInteractions({ navigate: (url) => (navigations.push(url), Promise.resolve()) }).start()

  document.pageRoot = page
  const shiftClick = clickEvent(sortLink, { shiftKey: true })
  listeners.get('click')(shiftClick)
  assert.equal(shiftClick.prevented, 1)
  assert.deepEqual(navigations, ['/items?sort=created_at:desc,name:asc'])

  const shiftEnter = keyEvent(sortLink, { key: 'Enter', shiftKey: true })
  listeners.get('keydown')(shiftEnter)
  assert.equal(shiftEnter.prevented, 1)
  assert.deepEqual(navigations, ['/items?sort=created_at:desc,name:asc', '/items?sort=created_at:desc,name:asc'])

  // 普通链接、无 Shift、重复按键或已被 confirmLeave 阻止的事件不触发多列排序键盘导航。
  const plainShiftEnter = keyEvent(plainLink, { key: 'Enter', shiftKey: true })
  const enterOnly = keyEvent(sortLink, { key: 'Enter', shiftKey: false })
  const repeated = keyEvent(sortLink, { key: 'Enter', shiftKey: true, repeat: true })
  const blocked = keyEvent(sortLink, { key: 'Enter', shiftKey: true, defaultPrevented: true })
  for (const ev of [plainShiftEnter, enterOnly, repeated, blocked]) listeners.get('keydown')(ev)
  assert.equal(plainShiftEnter.prevented, 0)
  assert.equal(enterOnly.prevented, 0)
  assert.equal(repeated.prevented, 0)
  assert.equal(navigations.length, 2)

  // detached 首屏或无 page root 时，多列排序链接仍阻止新窗口并同窗跳到 multi-sort 地址。
  page.dataset.livecellDetached = ''
  const detachedClick = clickEvent(sortLink, { shiftKey: true })
  listeners.get('click')(detachedClick)
  assert.equal(detachedClick.prevented, 1)
  assert.deepEqual(assigned, ['http://example.test/items?sort=created_at:desc,name:asc'])

  document.pageRoot = null
  const detachedEnter = keyEvent(sortLink, { key: 'Enter', shiftKey: true })
  listeners.get('keydown')(detachedEnter)
  assert.equal(detachedEnter.prevented, 1)
  assert.deepEqual(assigned, ['http://example.test/items?sort=created_at:desc,name:asc', 'http://example.test/items?sort=created_at:desc,name:asc'])

  const detachedPlain = clickEvent(plainLink, { shiftKey: true })
  listeners.get('click')(detachedPlain)
  assert.equal(detachedPlain.prevented, 0)
  assert.equal(assigned.length, 2)
  assert.equal(errors.length, 0)
})

test('submit interception calls the form action without native navigation', () => {
  const listeners = new Map()
  const calls = []
  const errors = []
  installInteractionGlobals(listeners, errors)
  const form = new FakeElement({ livecellSubmit: 'save', livecellParams: '[1]', livecellMetadata: '{"source":"form"}' })
  new KxedInteractions({ call: (...values) => (calls.push(values), Promise.resolve()) }).start()
  const event = clickEvent(form)
  listeners.get('submit')(event)
  assert.equal(event.prevented, 1)
  assert.equal(calls[0][0], 'save')
  assert.deepEqual(calls[0][2], [1])
  assert.deepEqual(calls[0][3], { source: 'form' })
  assert.equal(errors.length, 0)
})

test('clicks on a busy button are swallowed without relying on the disabled attribute', () => {
  const listeners = new Map()
  const calls = []
  const errors = []
  installInteractionGlobals(listeners, errors)
  new KxedInteractions({ call: (...values) => (calls.push(values), Promise.resolve()) }).start()
  const button = new FakeElement({ livecellClick: 'save', kxedBusy: 'true' })
  button.disabled = false

  const busy = clickEvent(new FakeElement({}, button))
  listeners.get('click')(busy)
  assert.equal(busy.prevented, 1)
  assert.equal(calls.length, 0)
  assert.equal(button.disabled, false)

  button.dataset.kxedBusy = 'false'
  listeners.get('click')(clickEvent(button))
  assert.equal(calls.length, 1)
  assert.equal(calls[0][0], 'save')
  assert.equal(errors.length, 0)
})

test('submits of a busy form are swallowed', () => {
  const listeners = new Map()
  const calls = []
  installInteractionGlobals(listeners, [])
  new KxedInteractions({ call: (...values) => (calls.push(values), Promise.resolve()) }).start()
  const form = new FakeElement({ livecellSubmit: 'save', kxedBusy: 'true' })
  const event = clickEvent(form)
  listeners.get('submit')(event)
  assert.equal(event.prevented, 1)
  assert.equal(calls.length, 0)
})

test('click flushes pending model updates into the same action', () => {
  const listeners = new Map()
  const errors = []
  const calls = []
  const updates = []
  const timers = new Map()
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
  new KxedInteractions({
    currentPage: () => 'page-a',
    call: (...values) => (calls.push(values), Promise.resolve()),
    update: (...values) => (updates.push(values), Promise.resolve()),
  }).start()
  const input = new EventInput({ livecellModel: 'field:role', livecellDebounce: '200' })
  input.value = 'engineer'
  listeners.get('input')({ target: input })
  assert.equal(timers.size, 1)
  listeners.get('click')(clickEvent(new FakeElement({ livecellClick: '$field.next', livecellParams: '["onboarding"]' })))
  assert.equal(timers.size, 0)
  assert.equal(updates.length, 0)
  assert.equal(calls.length, 1)
  assert.equal(calls[0][0], '$field.next')
  assert.deepEqual(calls[0][4], [{ path: 'field:role', value: 'engineer' }])
  assert.equal(errors.length, 0)
})

class FakeElement {
  constructor(dataset = {}, parentElement = null) {
    this.dataset = dataset
    this.parentElement = parentElement
    this.isConnected = true
  }

  closest(selector) {
    let element = this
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
  constructor(dataset) {
    super(dataset)
    this.nodeType = 1
    this.tagName = 'INPUT'
    this.checked = false
    this.type = 'text'
    this.value = ''
  }
}

function installInteractionGlobals(listeners, errors, timers = { setTimeout, clearTimeout }) {
  globalThis.Element = FakeElement
  globalThis.HTMLElement = FakeElement
  globalThis.HTMLInputElement = EventInput
  globalThis.HTMLSelectElement = class {}
  globalThis.HTMLTextAreaElement = class {}
  globalThis.CustomEvent = class {
    constructor(type, options = {}) {
      this.type = type
      this.detail = options.detail
    }
  }
  globalThis.document = {
    pageRoot: null,
    addEventListener: (name, handler) => listeners.set(name, handler),
    querySelector: (selector) => (selector === '[data-livecell-page]' ? globalThis.document.pageRoot : null),
  }
  globalThis.window = {
    location: { href: 'http://example.test/a', origin: 'http://example.test' },
    dispatchEvent(event) {
      if (event.type === 'livecell:error') errors.push(event.detail)
      return true
    },
    setTimeout: timers.setTimeout,
    clearTimeout: timers.clearTimeout,
  }
}

function clickEvent(target, overrides = {}) {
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

function keyEvent(target, overrides = {}) {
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

function runOnlyTimer(timers) {
  assert.equal(timers.size, 1)
  const [id, callback] = timers.entries().next().value
  timers.delete(id)
  callback()
}
