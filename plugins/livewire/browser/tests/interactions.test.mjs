import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { KxedInteractions } from '../dom/interactions.ts'

class FakeInput {
  constructor(model, value, checked) {
    this.dataset = { livewireModel: model, livewireValue: 'array' }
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
    this.dataset = { livewireModel: 'field:countries', livewireValue: 'array' }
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
  const interactions = new KxedInteractions({})
  const tags = new FakeInput('field:tags', 'rust | alpine |  | livewire', false)
  tags.dataset.livewireValue = 'tags'
  tags.dataset.livewireSeparator = '|'

  assert.deepEqual(interactions.value(first), ['admin'])
  assert.deepEqual(interactions.value(tags), ['rust', 'alpine', 'livewire'])
  assert.deepEqual(
    interactions.value(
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
    livewireClick: 'loadUserView',
    livewireParams: '[142,{"tableFilters":{"country":{"values":["us","ca"]}}}]',
    livewireMetadata: '{"source":"toolbar"}',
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

  action.dataset.livewireParams = '{"not":"an array"}'
  listeners.get('click')(clickEvent(action))
  assert.equal(calls.length, 1)
  assert.match(errors[0].message, /Invalid Livewire action arguments/)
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
  const input = new EventInput({ livewireModel: 'field:name', livewireEvents: 'change, focus, blur', livewireDebounce: '200' })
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
  const page = new FakeElement({ livewirePage: 'page-a' })
  const link = new FakeElement({ livewireNavigate: '' }, page)
  link.href = 'http://example.test/b?tab=details'
  link.download = ''
  link.target = ''
  new KxedInteractions({ navigate: (url) => (navigations.push(url), Promise.resolve()) }).start()

  const ordinary = clickEvent(link)
  listeners.get('click')(ordinary)
  assert.equal(ordinary.prevented, 1)
  assert.deepEqual(navigations, ['/b?tab=details'])

  const shifted = clickEvent(link, { shiftKey: true })
  listeners.get('click')(shifted)
  link.href = 'https://outside.example/b'
  const external = clickEvent(link)
  listeners.get('click')(external)
  assert.equal(shifted.prevented, 0)
  assert.equal(external.prevented, 0)
  assert.equal(navigations.length, 1)
  assert.equal(errors.length, 0)
})

test('submit interception calls the form action without native navigation', () => {
  const listeners = new Map()
  const calls = []
  const errors = []
  installInteractionGlobals(listeners, errors)
  const form = new FakeElement({ livewireSubmit: 'save', livewireParams: '[1]', livewireMetadata: '{"source":"form"}' })
  new KxedInteractions({ call: (...values) => (calls.push(values), Promise.resolve()) }).start()
  const event = clickEvent(form)
  listeners.get('submit')(event)
  assert.equal(event.prevented, 1)
  assert.equal(calls[0][0], 'save')
  assert.deepEqual(calls[0][2], [1])
  assert.deepEqual(calls[0][3], { source: 'form' })
  assert.equal(errors.length, 0)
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
  const input = new EventInput({ livewireModel: 'field:role', livewireDebounce: '200' })
  input.value = 'engineer'
  listeners.get('input')({ target: input })
  assert.equal(timers.size, 1)
  listeners.get('click')(clickEvent(new FakeElement({ livewireClick: '$field.next', livewireParams: '["onboarding"]' })))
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
      if (selector === '[data-livewire-page]' && Object.hasOwn(element.dataset, 'livewirePage')) return element
      if (selector === '[data-livewire-navigate]' && Object.hasOwn(element.dataset, 'livewireNavigate')) return element
      if (selector === '[data-livewire-click]' && Object.hasOwn(element.dataset, 'livewireClick')) return element
      if (selector === 'form[data-livewire-submit]' && Object.hasOwn(element.dataset, 'livewireSubmit')) return element
      if (selector === '[data-livewire-model]' && Object.hasOwn(element.dataset, 'livewireModel')) return element
      element = element.parentElement
    }
    return null
  }
}

class EventInput extends FakeElement {
  constructor(dataset) {
    super(dataset)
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
  globalThis.document = { addEventListener: (name, handler) => listeners.set(name, handler) }
  globalThis.window = {
    location: { href: 'http://example.test/a', origin: 'http://example.test' },
    dispatchEvent(event) {
      if (event.type === 'livewire:error') errors.push(event.detail)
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

function runOnlyTimer(timers) {
  assert.equal(timers.size, 1)
  const [id, callback] = timers.entries().next().value
  timers.delete(id)
  callback()
}
