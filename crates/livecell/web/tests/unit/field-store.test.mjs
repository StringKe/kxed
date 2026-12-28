import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { keepsClientValue } from '../../src/dom/deferred-fields.ts'
import { KxedFieldStore } from '../../src/dom/field-store.ts'
import { KxedInteractions } from '../../src/dom/interactions.ts'
import { KxedHooks } from '../../src/extensions/hooks.ts'

class FakeInput {
  constructor(dataset = {}, options = {}) {
    this.dataset = dataset
    this.nodeType = 1
    this.tagName = 'INPUT'
    this.type = options.type || 'text'
    this.value = options.value ?? ''
    this.defaultValue = this.value
    this.checked = options.checked ?? false
    this.isConnected = true
    this.group = options.group || null
  }

  closest(selector) {
    return selector === '[data-livecell-field]' ? this.group : null
  }
}

class FakeSelect {
  constructor(dataset, options) {
    this.dataset = dataset
    this.nodeType = 1
    this.tagName = 'SELECT'
    this.options = options
    this.value = ''
    this.isConnected = true
  }

  closest() {
    return null
  }
}

class FakeTextarea {}

class FakeRoot {
  constructor(controls, store) {
    this.controls = controls
    this.store = store
  }

  querySelectorAll() {
    return this.controls
  }

  querySelector(selector) {
    return selector === 'script[data-livecell-store]' && this.store !== null ? { textContent: JSON.stringify(this.store) } : null
  }
}

function installGlobals() {
  const documentListeners = new Map()
  globalThis.HTMLInputElement = FakeInput
  globalThis.HTMLSelectElement = FakeSelect
  globalThis.HTMLTextAreaElement = FakeTextarea
  globalThis.CustomEvent = class {
    constructor(type, options = {}) {
      this.type = type
      this.detail = options.detail
    }
  }
  globalThis.document = { addEventListener: (name, handler) => documentListeners.set(name, handler) }
  globalThis.window = { dispatchEvent: () => true }
  return documentListeners
}

test('$get reads rendered controls first and falls back to the server store snapshot', () => {
  installGlobals()
  const title = new FakeInput({ livecellModel: 'field:title' }, { value: 'Hello World' })
  const root = new FakeRoot([title], { title: 'server-side', meta: { locale: 'zh', tags: ['a', 'b'] } })
  const hooks = new KxedHooks()
  const store = new KxedFieldStore(hooks, () => root)
  store.start()

  assert.equal(store.get('title'), 'Hello World')
  assert.equal(store.get('meta.locale'), 'zh')
  assert.equal(store.get('meta.tags.1'), 'b')
  assert.equal(store.get('meta.tags.9'), undefined)
  assert.equal(store.get('meta.missing'), undefined)

  root.controls = [new FakeInput({ livecellRestore: 'field:title' }, { value: 'Rewritten' })]
  root.store = { meta: { locale: 'en' } }
  hooks.emit('morph.updated', { target: 'root' })

  assert.equal(store.get('title'), 'Rewritten')
  assert.equal(store.get('meta.locale'), 'en')

  root.controls = [new FakeInput({ livecellBind: 'field:title' }, { value: 'Deferred' })]
  hooks.emit('morph.updated', { target: 'root' })
  assert.equal(store.get('title'), 'Deferred', 'recovery 关闭时非 live 字段只带 bind')
})

test('$get never hands out snapshot values that still reference component state', () => {
  installGlobals()
  const root = new FakeRoot([], {
    members: [{ $ref: { key: 'a' }, email: 'z' }, { $ref: { fp: '00ff' } }],
    tags: ['rust', 'alpine'],
    profile: { links: [{ $ref: { key: 'l1' } }], name: 'Ada' },
  })
  const store = new KxedFieldStore(new KxedHooks(), () => root)

  assert.equal(store.get('members'), undefined)
  assert.equal(store.get('members.0'), undefined)
  assert.equal(store.get('members.1'), undefined)
  assert.equal(store.get('members.0.email'), 'z')
  assert.equal(store.get('profile'), undefined)
  assert.equal(store.get('profile.name'), 'Ada')
  assert.deepEqual(store.get('tags'), ['rust', 'alpine'])
})

test('$get addresses snapshot items by their own id and never by position', () => {
  installGlobals()
  const typed = new FakeInput({ livecellModel: 'field:members.@7.email' }, { value: 'typed@x' })
  const root = new FakeRoot([typed], {
    members: [{ id: 'a', email: 'a@x' }, { id: 7, email: 'b@x', phones: [{ id: 'p', number: '1' }] }, { $ref: { key: 'c' } }, { id: 'd' }, { id: 'd' }],
    profile: { '@7': 'object key' },
  })
  const store = new KxedFieldStore(new KxedHooks(), () => root)

  assert.equal(store.get('members.@7.email'), 'typed@x')
  assert.equal(store.get('members.@a.email'), 'a@x')
  assert.equal(store.get('members.@7.phones.@p.number'), '1')
  assert.equal(store.get('members.@c'), undefined)
  assert.equal(store.get('members.@d'), undefined)
  assert.equal(store.get('members.@missing.email'), undefined)
  assert.equal(store.get('profile.@7'), undefined)
})

test('$get and $set refuse every path the server field store would reject', () => {
  installGlobals()
  const root = new FakeRoot([], { name: 'ok' })
  const store = new KxedFieldStore(new KxedHooks(), () => root)

  const tooDeep = Array.from({ length: 33 }, (_, index) => 'level' + index).join('.')
  assert.equal(store.get(tooDeep), undefined)
  assert.equal(store.set(tooDeep, 'x'), false)
  assert.equal(store.set('items.99999.name', 'x'), false)
  assert.equal(store.set('__proto__.polluted', 'x'), false)
  assert.equal(store.set('rows.0.constructor', 'x'), false)
  assert.equal(store.set('a..b', 'x'), false)
  assert.equal(store.set('items.0.$ref', 'x'), false)
  assert.equal(store.set('$ref', 'x'), false)
  assert.equal(store.set('', 'x'), false)
  assert.deepEqual(store.flushStaged(), [])
  assert.equal({}.polluted, undefined)
  assert.equal(store.get('name'), 'ok')
})

test('$set writes bound controls in the shared value shapes', () => {
  installGlobals()
  const slug = new FakeInput({ livecellRestore: 'field:slug' })
  const tags = new FakeInput({ livecellModel: 'field:tags', livecellValue: 'tags', livecellSeparator: '|' })
  const agree = new FakeInput({ livecellRestore: 'field:agree' }, { type: 'checkbox' })
  const plan = new FakeInput({ livecellModel: 'field:plan' }, { type: 'radio', value: 'pro' })
  const countries = new FakeSelect({ livecellModel: 'field:countries', livecellValue: 'array' }, [
    { value: 'ae', selected: false },
    { value: 'us', selected: true },
    { value: 'gb', selected: false },
  ])
  plan.group = { querySelectorAll: () => [plan] }
  const store = new KxedFieldStore(new KxedHooks(), () => new FakeRoot([slug, tags, agree, plan, countries], {}))

  assert.equal(store.set('slug', 'hello-world'), true)
  assert.equal(store.set('tags', ['rust', 'alpine']), true)
  assert.equal(store.set('agree', true), true)
  assert.equal(store.set('plan', 'pro'), true)
  assert.equal(store.set('countries', ['ae', 'gb']), true)

  assert.equal(slug.value, 'hello-world')
  assert.equal(tags.value, 'rust|alpine')
  assert.equal(agree.checked, true)
  assert.equal(plan.checked, true)
  assert.deepEqual(
    countries.options.map((option) => option.selected),
    [true, false, true],
  )
  assert.equal(store.get('slug'), 'hello-world')
  assert.deepEqual(store.get('tags'), ['rust', 'alpine'])
  assert.equal(store.get('agree'), true)
  assert.equal(store.get('plan'), 'pro')
  assert.deepEqual(store.get('countries'), ['ae', 'gb'])
})

test('$set judges checkbox and boolean radio state with the server truthy set', () => {
  installGlobals()
  const flag = new FakeInput({ livecellModel: 'field:flag' }, { type: 'checkbox' })
  const yes = new FakeInput({ livecellModel: 'field:answer', livecellValue: 'boolean' }, { type: 'radio', value: '1' })
  const no = new FakeInput({ livecellModel: 'field:answer', livecellValue: 'boolean' }, { type: 'radio', value: '0' })
  const store = new KxedFieldStore(new KxedHooks(), () => new FakeRoot([flag, yes, no], {}))
  const cases = [
    ['yes', true],
    [2, true],
    ['1.0', true],
    [' ON ', true],
    ['2', true],
    [true, true],
    ['no', false],
    [0, false],
    ['0.0', false],
    [false, false],
    ['0x1', false],
  ]

  for (const [value, expected] of cases) {
    flag.checked = !expected
    assert.equal(store.set('flag', value), true)
    assert.equal(flag.checked, expected, `checkbox ${JSON.stringify(value)}`)
    store.set('answer', value)
    if (value === '0x1') {
      assert.equal(yes.checked || no.checked, false, 'unrecognised text selects neither option')
      continue
    }
    assert.equal(yes.checked, expected, `radio ${JSON.stringify(value)}`)
    assert.equal(no.checked, !expected, `radio ${JSON.stringify(value)}`)
  }
})

test('staged writes flush once, yield to later user input and cover paths without controls', () => {
  installGlobals()
  const slug = new FakeInput({ livecellRestore: 'field:slug' })
  const store = new KxedFieldStore(new KxedHooks(), () => new FakeRoot([slug], {}))

  store.set('slug', 'derived-slug')
  store.set('meta.locale', 'zh')
  slug.value = 'typed-by-user'

  assert.equal(store.get('slug'), 'typed-by-user')
  assert.equal(store.get('meta.locale'), 'zh')
  assert.deepEqual(store.flushStaged(), [
    { path: 'field:slug', value: 'typed-by-user' },
    { path: 'field:meta.locale', value: 'zh' },
  ])
  assert.deepEqual(store.flushStaged(), [])
  assert.equal(store.get('meta.locale'), undefined)
})

test('page transitions drop staged writes so they never reach the next page', () => {
  installGlobals()
  const hooks = new KxedHooks()
  const store = new KxedFieldStore(hooks, () => new FakeRoot([], {}))
  store.start()

  store.set('meta.locale', 'zh')
  hooks.emit('page.changed', { from: 'a', to: 'b' })

  assert.equal(store.get('meta.locale'), undefined)
  assert.deepEqual(store.flushStaged(), [])
})

test('field reads go through the Alpine reactive signal and every write bumps it', () => {
  const documentListeners = installGlobals()
  const tracked = []
  const store = new KxedFieldStore(new KxedHooks(), () => new FakeRoot([], { name: 'a' }))
  store.start()
  store.attach({
    morph() {},
    magic() {},
    reactive: (target) =>
      new Proxy(target, {
        get(object, key) {
          tracked.push('get:' + String(key))
          return object[key]
        },
        set(object, key, value) {
          tracked.push('set:' + String(key))
          object[key] = value
          return true
        },
      }),
  })

  tracked.length = 0
  assert.equal(store.get('name'), 'a')
  assert.ok(tracked.includes('get:revision'))
  assert.ok(tracked.includes('get:name'))

  // 按路径分桶：写 name 只触发 name，不触发无关路径 other
  assert.equal(store.get('other'), undefined)
  tracked.length = 0
  store.set('name', 'b')
  assert.ok(tracked.includes('set:name'))
  assert.ok(!tracked.includes('set:other'))

  // 父子路径互推（数组下标、重复条目）：rows 与 rows.0.code 互推更新
  assert.equal(store.get('rows'), undefined)
  assert.equal(store.get('rows.0.code'), undefined)
  tracked.length = 0
  store.set('rows.0.code', 'SKU-1')
  assert.ok(tracked.includes('set:rows'))
  assert.ok(tracked.includes('set:rows.0.code'))
  assert.ok(!tracked.includes('set:other'))

  tracked.length = 0
  store.set('rows', [])
  assert.ok(tracked.includes('set:rows'))
  assert.ok(tracked.includes('set:rows.0.code'))

  tracked.length = 0
  documentListeners.get('input')({})
  assert.ok(tracked.includes('set:revision'))

  tracked.length = 0
  documentListeners.get('change')({})
  assert.ok(tracked.includes('set:revision'))
})

test('runtime without Alpine reactive keeps $get and $set working', () => {
  installGlobals()
  const store = new KxedFieldStore(new KxedHooks(), () => new FakeRoot([], {}))
  store.attach({ morph() {}, magic() {} })

  assert.equal(store.set('meta.locale', 'zh'), true)
  assert.equal(store.get('meta.locale'), 'zh')
})

test('action batches carry staged $set writes with their field prefix', () => {
  const documentListeners = installGlobals()
  class FakeElement {
    constructor(dataset = {}, parentElement = null) {
      this.dataset = dataset
      this.parentElement = parentElement
      this.isConnected = true
    }

    closest(selector) {
      let element = this
      while (element) {
        if (selector === '[data-livecell-click]' && Object.hasOwn(element.dataset, 'livecellClick')) return element
        element = element.parentElement
      }
      return null
    }
  }
  globalThis.Element = FakeElement
  globalThis.HTMLElement = FakeElement

  const store = new KxedFieldStore(new KxedHooks(), () => new FakeRoot([], {}))
  store.set('meta.locale', 'zh')

  const calls = []
  new KxedInteractions({ call: (...values) => (calls.push(values), Promise.resolve()) }, (keep) => store.flushStaged(keep)).start()
  const action = new FakeElement({ livecellClick: 'save' })
  documentListeners.get('click')({
    target: action,
    button: 0,
    defaultPrevented: false,
    preventDefault() {
      this.defaultPrevented = true
    },
  })

  assert.equal(calls.length, 1)
  assert.deepEqual(calls[0][4], [{ path: 'field:meta.locale', value: 'zh' }])
  assert.deepEqual(store.flushStaged(), [])

  const drawer = new FakeInput({ livecellRestore: 'field:$drawer.nav' }, { type: 'hidden', value: 'false' })
  const drawerStore = new KxedFieldStore(new KxedHooks(), () => new FakeRoot([drawer], {}))
  drawerStore.set('$drawer.nav', true)
  assert.equal(keepsClientValue(drawer), true)
  drawerStore.flushStaged()
  assert.equal(keepsClientValue(drawer), false)
})
