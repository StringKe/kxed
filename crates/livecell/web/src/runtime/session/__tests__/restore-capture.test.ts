import { readFileSync } from 'node:fs'
import { WEB } from '#tests/paths'
import { expect, it, vi } from 'vite-plus/test'
import { defined } from '#tests/defined'
import { fake } from '#tests/fake'
import { restoreLimits, setPath, captureFormState } from '../page-restore'

type Store = ReturnType<typeof setPath>
type Row = Record<string, unknown>

interface FakeGroup {
  querySelectorAll: () => FakeInput[]
}

interface InputAttrs {
  dataset?: Record<string, string | undefined>
  type?: string
  value?: string
  defaultValue?: string
  checked?: boolean
  defaultChecked?: boolean
  options?: object[]
  group?: FakeGroup | null
}

interface FakeOption {
  value: string
  selected: boolean
  defaultSelected: boolean
}

interface PathFixture {
  cases: { name: string; steps: { path: string; value: unknown; store: unknown }[] }[]
  rejected: { name: string; path: string; store: Row }[]
}

class FakeInput {
  dataset: Record<string, string | undefined>
  nodeType = 1
  tagName = 'INPUT'
  type: string
  value: string
  defaultValue: string
  checked: boolean
  defaultChecked: boolean
  options: object[]
  group: FakeGroup | null
  isConnected = true

  constructor(attrs: InputAttrs = {}) {
    this.dataset = attrs.dataset ?? {}
    this.type = attrs.type ?? 'text'
    this.value = attrs.value ?? ''
    this.defaultValue = attrs.defaultValue ?? ''
    this.checked = attrs.checked ?? false
    this.defaultChecked = attrs.defaultChecked ?? false
    this.options = attrs.options ?? []
    this.group = attrs.group ?? null
  }

  closest(selector: string) {
    return selector === '[data-livecell-field]' ? this.group : null
  }
}

class FakeSelect {
  options: FakeOption[]
  dataset: Record<string, string | undefined>
  nodeType = 1
  tagName = 'SELECT'
  type = 'select-one'
  isConnected = true

  constructor(options: FakeOption[], dataset: Record<string, string | undefined> = {}) {
    this.options = options
    this.dataset = dataset
  }

  get value() {
    return this.options.find((option) => option.selected)?.value ?? ''
  }

  closest() {
    return null
  }
}

vi.stubGlobal('HTMLInputElement', FakeInput)
vi.stubGlobal('HTMLSelectElement', FakeSelect)
vi.stubGlobal('HTMLTextAreaElement', FakeInput)

class FakeRoot {
  dataset = {}
  store: unknown
  controls: object[]

  constructor(store: unknown, controls: object[]) {
    this.store = store
    this.controls = controls
  }

  querySelector(selector: string): object | null {
    return selector === 'script[data-livecell-store]' && this.store !== null ? { textContent: JSON.stringify(this.store) } : null
  }

  querySelectorAll(selector: string) {
    return selector === '[data-livecell-restore]' ? this.controls : []
  }

  contains() {
    return false
  }
}

const pageRoot = (store: unknown, controls: object[]) => fake<HTMLElement>(new FakeRoot(store, controls))
const pathFixture = () => JSON.parse(readFileSync(WEB + '../tests/fixtures/field-store-paths.json', 'utf8')) as PathFixture

it('setPath 与共用的 field-store 路径向量一致', () => {
  const fixture = pathFixture()
  for (const entry of fixture.cases) {
    let store: Store = {}
    for (const step of entry.steps) {
      store = setPath(store, step.path, JSON.parse(JSON.stringify(step.value)))
      expect(store, `${entry.name} 在路径 ${step.path} 处出现分歧`).toStrictEqual(step.store)
    }
  }
})

it('setPath 拒绝共用的超限路径向量，不改动 store', () => {
  const fixture = pathFixture()
  for (const entry of fixture.rejected) {
    const store = JSON.parse(JSON.stringify(entry.store)) as Row
    const started = Date.now()
    expect(setPath(store, entry.path, 'x'), `${entry.name} 必须原样返回 store`).toBe(store)
    expect(store, `${entry.name} 不能改动 store`).toStrictEqual(entry.store)
    expect(Date.now() - started < 1000, `${entry.name} 必须在任何扩张之前就被拒绝`).toBeTruthy()
  }
})

it('setPath 保持 rust 的终段与容器语义', () => {
  let store = setPath({}, 'name', 'alice')
  expect(store).toStrictEqual({ name: 'alice' })
  store = setPath({ members: [{ email: 'a' }] }, 'members.0.email', 'z')
  expect(store).toStrictEqual({ members: [{ email: 'z' }] })
  store = setPath({ tags: ['kxed', 'web'] }, 'tags.9', 'ignored')
  expect(store).toStrictEqual({ tags: ['kxed', 'web'] })
  // 标量容器上的终段写入被丢弃：schema/store.rs 的 match 对非容器 current 是 no-op。
  store = setPath({ flat: 'scalar' }, 'flat.deep', 1)
  expect(store).toStrictEqual({ flat: 'scalar' })
  store = setPath({ nested: { inner: 'x' } }, 'nested.0', 1)
  expect(store).toStrictEqual({ nested: { 0: 1, inner: 'x' } })
  store = setPath({}, 'a.b', 'v')
  expect(store).toStrictEqual({ a: { b: 'v' } })
})

it('setPath 拒绝原型污染路径段', () => {
  const store = {}
  expect(setPath(store, '__proto__.polluted', 1)).toBe(store)
  expect(({} as { polluted?: unknown }).polluted).toBe(undefined)
  expect(setPath(store, 'value.constructor', 1)).toBe(store)
  expect(store).toStrictEqual({})
})

it('捕获时把 store 快照与仅有的脏 DOM 值合并', () => {
  const dirty = new FakeInput({ dataset: { livecellRestore: 'field:filters.query' }, value: 'hello', defaultValue: '' })
  const clean = new FakeInput({ dataset: { livecellRestore: 'field:volume' }, value: '42', defaultValue: '42' })
  const root = pageRoot({ volume: 42, filters: { page: 2 } }, [dirty, clean])
  const capture = captureFormState(root, [], restoreLimits())
  expect(capture.truncated).toStrictEqual([])
  // 脏值路径排序优先，其余按字典序。
  expect(capture.updates).toStrictEqual([
    { path: 'field:filters.query', value: 'hello' },
    { path: 'field:filters.page', value: 2 },
    { path: 'field:volume', value: 42 },
  ])
})

it('捕获时收集移到页面根节点之外的已打开弹窗里的脏输入', () => {
  const fields = ['field:title', 'field:$modal:edit.note', 'field:$modal:new.title', 'field:$modal:copy.query']
  // 顺序不作要求，所以按路径排好再比；toStrictEqual 比元素是对象的 Set 时，不分缺失的字段与值为 undefined 的字段。
  const sorted = (updates: { path: string; value: unknown }[]) => updates.toSorted((a, b) => a.path.localeCompare(b.path))
  try {
    for (let mask = 0; mask < 1 << fields.length; mask++) {
      const expected: { path: string; value: string }[] = []
      const [inPage, ...portals] = fields.map((path, index) => {
        const value = mask & (1 << index) ? `draft ${index}` : ''
        if (value) expected.push({ path, value })
        return pageRoot({}, [new FakeInput({ dataset: { livecellRestore: path }, value })])
      })
      vi.stubGlobal('document', { querySelectorAll: (selector: string) => (selector === 'body > [data-kxed-portal]' ? portals : []) })
      const capture = captureFormState(defined(inPage, '页面根'), [], restoreLimits())
      expect(sorted(capture.updates), `mask=${mask}`).toStrictEqual(sorted(expected))
      expect(capture.updates.length).toBe(expected.length)
    }
  } finally {
    Reflect.deleteProperty(globalThis, 'document')
  }
})

it('没有 store 块时仍用 DOM 脏值重挂载', () => {
  const dirty = new FakeInput({ dataset: { livecellRestore: 'field:name' }, value: 'Alice', defaultValue: '' })
  const capture = captureFormState(pageRoot(null, [dirty]), [], restoreLimits())
  expect(capture.updates).toStrictEqual([{ path: 'field:name', value: 'Alice' }])
  const empty = captureFormState(pageRoot(null, []), [], restoreLimits())
  expect(empty).toStrictEqual({ updates: [], truncated: [], storeTruncated: false })
})

it('捕获时读取单选组、复选框数组与 combobox 的隐藏值', () => {
  const group: FakeGroup = { querySelectorAll: () => [radioB, radioA] }
  const radioA = new FakeInput({ type: 'radio', dataset: { livecellRestore: 'field:plan' }, value: 'pro', checked: true, defaultChecked: false, group })
  const radioB = new FakeInput({ type: 'radio', dataset: { livecellRestore: 'field:plan' }, value: 'team', checked: false, defaultChecked: true, group })
  const tags: FakeInput = new FakeInput({ type: 'checkbox', dataset: { livecellRestore: 'field:roles', livecellValue: 'array' }, value: 'admin', checked: true, group: { querySelectorAll: () => [tags] } })
  const combobox = new FakeInput({ type: 'hidden', dataset: { livecellRestore: 'field:channels', livecellValue: 'array' }, value: 'mail,sms' })
  const select = new FakeSelect(
    [
      { value: 'a', selected: false, defaultSelected: true },
      { value: 'b', selected: true, defaultSelected: false },
    ],
    { livecellRestore: 'field:choice' },
  )
  const untouchedRadio: FakeInput = new FakeInput({ type: 'radio', dataset: { livecellRestore: 'field:tier' }, value: 'free', checked: true, defaultChecked: true, group: { querySelectorAll: () => [untouchedRadio] } })
  const root = pageRoot({}, [radioA, radioB, tags, combobox, select, untouchedRadio])
  const capture = captureFormState(root, [], restoreLimits())
  const values = Object.fromEntries(capture.updates.map((update) => [update.path, update.value]))
  expect(values['field:plan']).toBe('pro')
  expect(values['field:roles']).toStrictEqual(['admin'])
  expect(values['field:channels']).toStrictEqual(['mail', 'sms'])
  expect(values['field:choice']).toBe('b')
  expect(values['field:tier']).toBe(undefined)
})

it('捕获时标量数组与对象数组整体重放', () => {
  const root = pageRoot({ region: ['eu', 'us'], items: [{ $ref: { key: 'a' }, name: 'a' }, { $ref: { fp: '00ff' } }] }, [])
  const capture = captureFormState(root, [], restoreLimits())
  expect(capture.updates).toStrictEqual([
    { path: 'field:items', value: [{ $ref: { key: 'a' }, name: 'a' }, { $ref: { fp: '00ff' } }] },
    { path: 'field:region', value: ['eu', 'us'] },
  ])
})

it('超限的集合整体丢弃，不在条目之间留空洞', () => {
  const rows = Array.from({ length: 30 }, (_, index) => ({ $ref: { key: index }, a: index, b: index, c: index, d: index }))
  const dirty = new FakeInput({ dataset: { livecellRestore: 'field:rows.3.a' }, value: 'typed', defaultValue: '' })
  const capture = captureFormState(pageRoot({ rows, title: 't' }, [dirty]), [], restoreLimits())
  expect(capture.truncated).toStrictEqual([])
  expect(capture.updates[0]?.path).toBe('field:rows')
  const replayed = defined(capture.updates[0], '整组更新').value as Row[]
  expect(replayed.length).toBe(30)
  expect(replayed[3]?.a).toBe('typed')
  expect(replayed[9]).toStrictEqual(rows[9])

  const tight = captureFormState(pageRoot({ rows, title: 't' }, []), [], restoreLimits(128, 256))
  expect(tight.updates).toStrictEqual([{ path: 'field:title', value: 't' }])
  expect(tight.truncated).toStrictEqual(['field:rows'])
})

it('指向快照里没有的数组的脏条目路径保持单条路径，交给服务端解析', () => {
  const dirty = new FakeInput({ dataset: { livecellRestore: 'field:members.3.name' }, value: 'Grace', defaultValue: '' })
  const capture = captureFormState(pageRoot({ title: 't' }, [dirty]), [{ path: 'field:tags.1', value: 'b' }], restoreLimits())
  expect(capture.updates).toStrictEqual([
    { path: 'field:members.3.name', value: 'Grace' },
    { path: 'field:tags.1', value: 'b' },
    { path: 'field:title', value: 't' },
  ])
})

it('按标识寻址的脏路径排在所指数组之后，不改写整个数组', () => {
  const items = [{ $ref: { key: 'a' } }, { $ref: { key: 'b' }, note: 'old' }]
  const dirty = new FakeInput({ dataset: { livecellRestore: 'field:items.@b.note' }, value: 'typed', defaultValue: '' })
  const capture = captureFormState(pageRoot({ items }, [dirty]), [{ path: 'field:items.@a.note', value: 'pending' }], restoreLimits())
  expect(capture.updates).toStrictEqual([
    { path: 'field:items', value: items },
    { path: 'field:items.@a.note', value: 'pending' },
    { path: 'field:items.@b.note', value: 'typed' },
  ])
})

it('setPath 把标识路径段留给服务端，快照里 @ 开头的键留在父级内', () => {
  const store = { items: [{ id: 3 }] }
  expect(setPath(store, 'items.@3.note', 'x')).toBe(store)
  expect(store).toStrictEqual({ items: [{ id: 3 }] })
  const capture = captureFormState(pageRoot({ form: { '@type': 'card', name: 'n' } }, []), [], restoreLimits())
  expect(capture.updates).toStrictEqual([{ path: 'field:form', value: { '@type': 'card', name: 'n' } }])
})

it('捕获时嵌套数组、混合数组与含空对象的条目整体重放', () => {
  const snapshot = {
    rows: [['a', 'b'], ['c']],
    mixed: [{ id: 1, a: 1 }, 's'],
    holes: [{ a: 1 }, {}],
  }
  const dirty = new FakeInput({ dataset: { livecellRestore: 'field:rows.1' }, value: 'typed', defaultValue: '' })
  const capture = captureFormState(pageRoot(snapshot, [dirty]), [], restoreLimits(1, 4096))
  expect(capture.updates, '含脏路径的整值条目保持优先').toStrictEqual([{ path: 'field:rows', value: [['a', 'b'], 'typed'] }])

  const full = captureFormState(pageRoot(snapshot, []), [], restoreLimits())
  expect(full.updates.map((update) => update.path)).toStrictEqual(['field:holes', 'field:mixed', 'field:rows'])
  const rebuilt = full.updates.reduce<Store>((store, update) => setPath(store, update.path.slice('field:'.length), update.value), {})
  expect(rebuilt).toStrictEqual(snapshot)
})

it('捕获时键不是普通路径段的记录整体重放', () => {
  const snapshot = {
    prices: { 10000: 5 },
    labels: { 'v1.2': 'x' },
    ids: { 3: 'c' },
    form: { name: 'n', meta: { 'a.b': 1 } },
    7: { a: 1 },
    'x.y': 'dropped',
    $ref: 'dropped',
  }
  const capture = captureFormState(pageRoot(snapshot, []), [], restoreLimits())
  expect(capture.updates).toStrictEqual([
    { path: 'field:7', value: { a: 1 } },
    { path: 'field:form.meta', value: { 'a.b': 1 } },
    { path: 'field:form.name', value: 'n' },
    { path: 'field:ids', value: { 3: 'c' } },
    { path: 'field:labels', value: { 'v1.2': 'x' } },
    { path: 'field:prices', value: { 10000: 5 } },
  ])
  const deep = Array.from({ length: 33 }, (_, index) => 'k' + index)
  const nested = deep.reduceRight<unknown>((value, key) => ({ [key]: value }), 'leaf')
  const bounded = captureFormState(pageRoot(nested, []), [], restoreLimits())
  expect(bounded.updates.length).toBe(1)
  expect(bounded.updates[0]?.path).toBe('field:' + deep.slice(0, 32).join('.'))
  expect(bounded.updates[0]?.value).toStrictEqual({ k32: 'leaf' })
})

it('捕获时按操作数与请求字节数截断，脏路径优先', () => {
  const dirty = new FakeInput({ dataset: { livecellRestore: 'field:query' }, value: 'keep-me', defaultValue: '' })
  const root = pageRoot({ alpha: 'a', beta: 'b', gamma: 'c' }, [dirty])
  const capture = captureFormState(root, [], restoreLimits(2, 4096))
  expect(capture.updates).toStrictEqual([
    { path: 'field:query', value: 'keep-me' },
    { path: 'field:alpha', value: 'a' },
  ])
  expect(capture.truncated).toStrictEqual(['field:beta', 'field:gamma'])
  const byteCapped = captureFormState(pageRoot({ big: 'x'.repeat(200) }, []), [], restoreLimits(16, 64))
  expect(byteCapped.updates).toStrictEqual([])
  expect(byteCapped.truncated).toStrictEqual(['field:big'])
})

it('捕获时防抖中的待发值优先级最高', () => {
  const root = pageRoot({ query: 'stale' }, [])
  const capture = captureFormState(root, [{ path: 'field:query', value: 'typed-now' }], restoreLimits())
  expect(capture.updates).toStrictEqual([{ path: 'field:query', value: 'typed-now' }])
})

it('恢复上限缺失或非法时回退到安全默认值，并推导字节预算', () => {
  expect(restoreLimits()).toStrictEqual({ operations: 128, requestBytes: 48 * 1024 })
  expect(restoreLimits(64, 65536)).toStrictEqual({ operations: 64, requestBytes: 49152 })
  expect(restoreLimits(Number.NaN, -1)).toStrictEqual({ operations: 128, requestBytes: 48 * 1024 })
})

it('捕获时带出页面区域上服务端的 store 截断标记', () => {
  const root = new FakeRoot({ name: 'alice' }, [])
  const lookup = root.querySelector.bind(root)
  root.querySelector = (selector) => (selector === '[data-livecell-store-truncated]' ? { id: 'lc-page-a' } : lookup(selector))
  const capture = captureFormState(fake<HTMLElement>(root), [], restoreLimits())
  expect(capture.storeTruncated).toBe(true)
  expect(capture.updates).toStrictEqual([{ path: 'field:name', value: 'alice' }])
  const intact = captureFormState(pageRoot({ name: 'alice' }, []), [], restoreLimits())
  expect(intact.storeTruncated).toBe(false)
})
