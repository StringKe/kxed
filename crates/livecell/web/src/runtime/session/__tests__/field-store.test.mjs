import { expect, it } from 'vite-plus/test'
import { keepsClientValue } from '#runtime/dom/deferred-fields'
import { KxedFieldStore } from '../field-store'
import { KxedInteractions } from '../interactions'
import { KxedHooks } from '#runtime/behavior/hooks'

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

it('$get 优先读渲染出的控件，没有控件时退回服务端 store 快照', () => {
  installGlobals()
  const title = new FakeInput({ livecellModel: 'field:title' }, { value: 'Hello World' })
  const root = new FakeRoot([title], { title: 'server-side', meta: { locale: 'zh', tags: ['a', 'b'] } })
  const hooks = new KxedHooks()
  const store = new KxedFieldStore(hooks, () => root)
  store.start()

  expect(store.get('title')).toBe('Hello World')
  expect(store.get('meta.locale')).toBe('zh')
  expect(store.get('meta.tags.1')).toBe('b')
  expect(store.get('meta.tags.9')).toBe(undefined)
  expect(store.get('meta.missing')).toBe(undefined)

  root.controls = [new FakeInput({ livecellRestore: 'field:title' }, { value: 'Rewritten' })]
  root.store = { meta: { locale: 'en' } }
  hooks.emit('morph.updated', { target: 'root' })

  expect(store.get('title')).toBe('Rewritten')
  expect(store.get('meta.locale')).toBe('en')

  root.controls = [new FakeInput({ livecellBind: 'field:title' }, { value: 'Deferred' })]
  hooks.emit('morph.updated', { target: 'root' })
  expect(store.get('title'), 'recovery 关闭时非 live 字段只带 bind').toBe('Deferred')
})

it('$get 从不交出仍引用组件状态的快照值', () => {
  installGlobals()
  const root = new FakeRoot([], {
    members: [{ $ref: { key: 'a' }, email: 'z' }, { $ref: { fp: '00ff' } }],
    tags: ['rust', 'alpine'],
    profile: { links: [{ $ref: { key: 'l1' } }], name: 'Ada' },
  })
  const store = new KxedFieldStore(new KxedHooks(), () => root)

  expect(store.get('members')).toBe(undefined)
  expect(store.get('members.0')).toBe(undefined)
  expect(store.get('members.1')).toBe(undefined)
  expect(store.get('members.0.email')).toBe('z')
  expect(store.get('profile')).toBe(undefined)
  expect(store.get('profile.name')).toBe('Ada')
  expect(store.get('tags')).toStrictEqual(['rust', 'alpine'])
})

it('$get 按快照条目自己的 id 寻址，从不按位置', () => {
  installGlobals()
  const typed = new FakeInput({ livecellModel: 'field:members.@7.email' }, { value: 'typed@x' })
  const root = new FakeRoot([typed], {
    members: [{ id: 'a', email: 'a@x' }, { id: 7, email: 'b@x', phones: [{ id: 'p', number: '1' }] }, { $ref: { key: 'c' } }, { id: 'd' }, { id: 'd' }],
    profile: { '@7': 'object key' },
  })
  const store = new KxedFieldStore(new KxedHooks(), () => root)

  expect(store.get('members.@7.email')).toBe('typed@x')
  expect(store.get('members.@a.email')).toBe('a@x')
  expect(store.get('members.@7.phones.@p.number')).toBe('1')
  expect(store.get('members.@c')).toBe(undefined)
  expect(store.get('members.@d')).toBe(undefined)
  expect(store.get('members.@missing.email')).toBe(undefined)
  expect(store.get('profile.@7')).toBe(undefined)
})

it('$get 与 $set 拒绝服务端字段存储会拒绝的所有路径', () => {
  installGlobals()
  const root = new FakeRoot([], { name: 'ok' })
  const store = new KxedFieldStore(new KxedHooks(), () => root)

  const tooDeep = Array.from({ length: 33 }, (_, index) => 'level' + index).join('.')
  expect(store.get(tooDeep)).toBe(undefined)
  expect(store.set(tooDeep, 'x')).toBe(false)
  expect(store.set('items.99999.name', 'x')).toBe(false)
  expect(store.set('__proto__.polluted', 'x')).toBe(false)
  expect(store.set('rows.0.constructor', 'x')).toBe(false)
  expect(store.set('a..b', 'x')).toBe(false)
  expect(store.set('items.0.$ref', 'x')).toBe(false)
  expect(store.set('$ref', 'x')).toBe(false)
  expect(store.set('', 'x')).toBe(false)
  expect(store.flushStaged()).toStrictEqual([])
  expect({}.polluted).toBe(undefined)
  expect(store.get('name')).toBe('ok')
})

it('$set 按共用的取值形状写入绑定控件', () => {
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

  expect(store.set('slug', 'hello-world')).toBe(true)
  expect(store.set('tags', ['rust', 'alpine'])).toBe(true)
  expect(store.set('agree', true)).toBe(true)
  expect(store.set('plan', 'pro')).toBe(true)
  expect(store.set('countries', ['ae', 'gb'])).toBe(true)

  expect(slug.value).toBe('hello-world')
  expect(tags.value).toBe('rust|alpine')
  expect(agree.checked).toBe(true)
  expect(plan.checked).toBe(true)
  expect(countries.options.map((option) => option.selected)).toStrictEqual([true, false, true])
  expect(store.get('slug')).toBe('hello-world')
  expect(store.get('tags')).toStrictEqual(['rust', 'alpine'])
  expect(store.get('agree')).toBe(true)
  expect(store.get('plan')).toBe('pro')
  expect(store.get('countries')).toStrictEqual(['ae', 'gb'])
})

it('$set 按服务端的真值集合判定复选框与布尔单选的状态', () => {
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
    expect(store.set('flag', value)).toBe(true)
    expect(flag.checked, `checkbox ${JSON.stringify(value)}`).toBe(expected)
    store.set('answer', value)
    if (value === '0x1') {
      expect(yes.checked || no.checked, '无法识别的文本两个选项都不选').toBe(false)
      continue
    }
    expect(yes.checked, `radio ${JSON.stringify(value)}`).toBe(expected)
    expect(no.checked, `radio ${JSON.stringify(value)}`).toBe(!expected)
  }
})

it('暂存写入只冲刷一次，让位于之后的用户输入，并覆盖没有控件的路径', () => {
  installGlobals()
  const slug = new FakeInput({ livecellRestore: 'field:slug' })
  const store = new KxedFieldStore(new KxedHooks(), () => new FakeRoot([slug], {}))

  store.set('slug', 'derived-slug')
  store.set('meta.locale', 'zh')
  slug.value = 'typed-by-user'

  expect(store.get('slug')).toBe('typed-by-user')
  expect(store.get('meta.locale')).toBe('zh')
  expect(store.flushStaged()).toStrictEqual([
    { path: 'field:slug', value: 'typed-by-user' },
    { path: 'field:meta.locale', value: 'zh' },
  ])
  expect(store.flushStaged()).toStrictEqual([])
  expect(store.get('meta.locale')).toBe(undefined)
})

it('页面切换时丢弃暂存写入，不会带到下一页', () => {
  installGlobals()
  const hooks = new KxedHooks()
  const store = new KxedFieldStore(hooks, () => new FakeRoot([], {}))
  store.start()

  store.set('meta.locale', 'zh')
  hooks.emit('page.changed', { from: 'a', to: 'b' })

  expect(store.get('meta.locale')).toBe(undefined)
  expect(store.flushStaged()).toStrictEqual([])
})

it('字段读取经过 Alpine 响应式信号，每次写入都让信号递增', () => {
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
  expect(store.get('name')).toBe('a')
  expect(tracked.includes('get:revision')).toBeTruthy()
  expect(tracked.includes('get:name')).toBeTruthy()

  // 按路径分桶：写 name 只触发 name，不触发无关路径 other
  expect(store.get('other')).toBe(undefined)
  tracked.length = 0
  store.set('name', 'b')
  expect(tracked.includes('set:name')).toBeTruthy()
  expect(!tracked.includes('set:other')).toBeTruthy()

  // 父子路径互推（数组下标、重复条目）：rows 与 rows.0.code 互推更新
  expect(store.get('rows')).toBe(undefined)
  expect(store.get('rows.0.code')).toBe(undefined)
  tracked.length = 0
  store.set('rows.0.code', 'SKU-1')
  expect(tracked.includes('set:rows')).toBeTruthy()
  expect(tracked.includes('set:rows.0.code')).toBeTruthy()
  expect(!tracked.includes('set:other')).toBeTruthy()

  tracked.length = 0
  store.set('rows', [])
  expect(tracked.includes('set:rows')).toBeTruthy()
  expect(tracked.includes('set:rows.0.code')).toBeTruthy()

  tracked.length = 0
  documentListeners.get('input')({})
  expect(tracked.includes('set:revision')).toBeTruthy()

  tracked.length = 0
  documentListeners.get('change')({})
  expect(tracked.includes('set:revision')).toBeTruthy()
})

it('没有 Alpine reactive 的 runtime 下 $get 与 $set 照常工作', () => {
  installGlobals()
  const store = new KxedFieldStore(new KxedHooks(), () => new FakeRoot([], {}))
  store.attach({ morph() {}, magic() {} })

  expect(store.set('meta.locale', 'zh')).toBe(true)
  expect(store.get('meta.locale')).toBe('zh')
})

it('动作批次带上 $set 暂存的写入，并加字段前缀', () => {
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

  expect(calls.length).toBe(1)
  expect(calls[0][4]).toStrictEqual([{ path: 'field:meta.locale', value: 'zh' }])
  expect(store.flushStaged()).toStrictEqual([])

  const drawer = new FakeInput({ livecellRestore: 'field:$drawer.nav' }, { type: 'hidden', value: 'false' })
  const drawerStore = new KxedFieldStore(new KxedHooks(), () => new FakeRoot([drawer], {}))
  drawerStore.set('$drawer.nav', true)
  expect(keepsClientValue(drawer)).toBe(true)
  drawerStore.flushStaged()
  expect(keepsClientValue(drawer)).toBe(false)
})
