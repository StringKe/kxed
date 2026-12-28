import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { test } from 'vite-plus/test'
import { restoreLimits, setPath, captureFormState } from '../../src/client/page-restore.ts'

class FakeInput {
  constructor(attrs = {}) {
    this.dataset = attrs.dataset || {}
    this.nodeType = 1
    this.tagName = 'INPUT'
    this.type = attrs.type || 'text'
    this.value = attrs.value ?? ''
    this.defaultValue = attrs.defaultValue ?? ''
    this.checked = attrs.checked ?? false
    this.defaultChecked = attrs.defaultChecked ?? false
    this.options = attrs.options || []
    this.group = attrs.group || null
    this.isConnected = true
  }

  closest(selector) {
    return selector === '[data-livecell-field]' ? this.group : null
  }
}

class FakeSelect {
  constructor(options, dataset = {}) {
    this.options = options
    this.dataset = dataset
    this.nodeType = 1
    this.tagName = 'SELECT'
    this.type = 'select-one'
    this.isConnected = true
  }

  get value() {
    return this.options.find((option) => option.selected)?.value ?? ''
  }

  closest() {
    return null
  }
}

globalThis.HTMLInputElement = FakeInput
globalThis.HTMLSelectElement = FakeSelect
globalThis.HTMLTextAreaElement = FakeInput

class FakeRoot {
  constructor(store, controls) {
    this.dataset = {}
    this.store = store
    this.controls = controls
  }

  querySelector(selector) {
    return selector === 'script[data-livecell-store]' && this.store !== null ? { textContent: JSON.stringify(this.store) } : null
  }

  querySelectorAll(selector) {
    return selector === '[data-livecell-restore]' ? this.controls : []
  }

  contains() {
    return false
  }
}

test('setPath matches the shared field-store path vectors', () => {
  const fixture = JSON.parse(readFileSync(fileURLToPath(new URL('../../../tests/fixtures/field-store-paths.json', import.meta.url)), 'utf8'))
  for (const entry of fixture.cases) {
    let store = {}
    for (const step of entry.steps) {
      store = setPath(store, step.path, JSON.parse(JSON.stringify(step.value)))
      assert.deepEqual(store, step.store, `${entry.name} diverges at path ${step.path}`)
    }
  }
})

test('setPath rejects the shared over-limit path vectors without touching the store', () => {
  const fixture = JSON.parse(readFileSync(fileURLToPath(new URL('../../../tests/fixtures/field-store-paths.json', import.meta.url)), 'utf8'))
  for (const entry of fixture.rejected) {
    const store = JSON.parse(JSON.stringify(entry.store))
    const started = Date.now()
    assert.equal(setPath(store, entry.path, 'x'), store, `${entry.name} must return the store untouched`)
    assert.deepEqual(store, entry.store, `${entry.name} must not change the store`)
    assert.ok(Date.now() - started < 1000, `${entry.name} must be rejected before any growth`)
  }
})

test('setPath keeps the rust terminal and container semantics', () => {
  let store = setPath({}, 'name', 'alice')
  assert.deepEqual(store, { name: 'alice' })
  store = setPath({ members: [{ email: 'a' }] }, 'members.0.email', 'z')
  assert.deepEqual(store, { members: [{ email: 'z' }] })
  store = setPath({ tags: ['kxed', 'web'] }, 'tags.9', 'ignored')
  assert.deepEqual(store, { tags: ['kxed', 'web'] })
  // 标量容器上的终段写入被丢弃：schema/store.rs 的 match 对非容器 current 是 no-op。
  store = setPath({ flat: 'scalar' }, 'flat.deep', 1)
  assert.deepEqual(store, { flat: 'scalar' })
  store = setPath({ nested: { inner: 'x' } }, 'nested.0', 1)
  assert.deepEqual(store, { nested: { 0: 1, inner: 'x' } })
  store = setPath({}, 'a.b', 'v')
  assert.deepEqual(store, { a: { b: 'v' } })
})

test('setPath refuses prototype pollution segments', () => {
  const store = {}
  assert.equal(setPath(store, '__proto__.polluted', 1), store)
  assert.equal({}.polluted, undefined)
  assert.equal(setPath(store, 'value.constructor', 1), store)
  assert.deepEqual(store, {})
})

test('capture merges store snapshot with dirty DOM values only', () => {
  const dirty = new FakeInput({ dataset: { livecellRestore: 'field:filters.query' }, value: 'hello', defaultValue: '' })
  const clean = new FakeInput({ dataset: { livecellRestore: 'field:volume' }, value: '42', defaultValue: '42' })
  const root = new FakeRoot({ volume: 42, filters: { page: 2 } }, [dirty, clean])
  const capture = captureFormState(root, [], restoreLimits())
  assert.deepEqual(capture.truncated, [])
  // 脏值路径排序优先，其余按字典序。
  assert.deepEqual(capture.updates, [
    { path: 'field:filters.query', value: 'hello' },
    { path: 'field:filters.page', value: 2 },
    { path: 'field:volume', value: 42 },
  ])
})

test('capture collects dirty inputs of an open modal portaled out of the page root', () => {
  const fields = ['field:title', 'field:$modal:edit.note', 'field:$modal:new.title', 'field:$modal:copy.query']
  try {
    for (let mask = 0; mask < 1 << fields.length; mask++) {
      const expected = []
      const [inPage, ...portals] = fields.map((path, index) => {
        const value = mask & (1 << index) ? `draft ${index}` : ''
        if (value) expected.push({ path, value })
        return new FakeRoot({}, [new FakeInput({ dataset: { livecellRestore: path }, value })])
      })
      globalThis.document = { querySelectorAll: (selector) => (selector === 'body > [data-kxed-portal]' ? portals : []) }
      const capture = captureFormState(inPage, [], restoreLimits())
      assert.deepEqual(new Set(capture.updates), new Set(expected), `mask=${mask}`)
      assert.equal(capture.updates.length, expected.length)
    }
  } finally {
    delete globalThis.document
  }
})

test('capture without a store block still remounts with DOM dirty values', () => {
  const dirty = new FakeInput({ dataset: { livecellRestore: 'field:name' }, value: 'Alice', defaultValue: '' })
  const capture = captureFormState(new FakeRoot(null, [dirty]), [], restoreLimits())
  assert.deepEqual(capture.updates, [{ path: 'field:name', value: 'Alice' }])
  const empty = captureFormState(new FakeRoot(null, []), [], restoreLimits())
  assert.deepEqual(empty, { updates: [], truncated: [], storeTruncated: false })
})

test('capture reads radio groups, checkbox arrays and combobox hidden values', () => {
  const group = { querySelectorAll: () => [radioB, radioA] }
  const radioA = new FakeInput({ type: 'radio', dataset: { livecellRestore: 'field:plan' }, value: 'pro', checked: true, defaultChecked: false, group })
  const radioB = new FakeInput({ type: 'radio', dataset: { livecellRestore: 'field:plan' }, value: 'team', checked: false, defaultChecked: true, group })
  const tags = new FakeInput({ type: 'checkbox', dataset: { livecellRestore: 'field:roles', livecellValue: 'array' }, value: 'admin', checked: true, group: { querySelectorAll: () => [tags] } })
  const combobox = new FakeInput({ type: 'hidden', dataset: { livecellRestore: 'field:channels', livecellValue: 'array' }, value: 'mail,sms' })
  const select = new FakeSelect(
    [
      { value: 'a', selected: false, defaultSelected: true },
      { value: 'b', selected: true, defaultSelected: false },
    ],
    { livecellRestore: 'field:choice' },
  )
  const untouchedRadio = new FakeInput({ type: 'radio', dataset: { livecellRestore: 'field:tier' }, value: 'free', checked: true, defaultChecked: true, group: { querySelectorAll: () => [untouchedRadio] } })
  const root = new FakeRoot({}, [radioA, radioB, tags, combobox, select, untouchedRadio])
  const capture = captureFormState(root, [], restoreLimits())
  const values = Object.fromEntries(capture.updates.map((update) => [update.path, update.value]))
  assert.equal(values['field:plan'], 'pro')
  assert.deepEqual(values['field:roles'], ['admin'])
  assert.deepEqual(values['field:channels'], ['mail', 'sms'])
  assert.equal(values['field:choice'], 'b')
  assert.equal(values['field:tier'], undefined)
})

test('capture replays scalar and object arrays whole', () => {
  const root = new FakeRoot({ region: ['eu', 'us'], items: [{ $ref: { key: 'a' }, name: 'a' }, { $ref: { fp: '00ff' } }] }, [])
  const capture = captureFormState(root, [], restoreLimits())
  assert.deepEqual(capture.updates, [
    { path: 'field:items', value: [{ $ref: { key: 'a' }, name: 'a' }, { $ref: { fp: '00ff' } }] },
    { path: 'field:region', value: ['eu', 'us'] },
  ])
})

test('a truncated collection is dropped whole instead of leaving holes between its items', () => {
  const rows = Array.from({ length: 30 }, (_, index) => ({ $ref: { key: index }, a: index, b: index, c: index, d: index }))
  const dirty = new FakeInput({ dataset: { livecellRestore: 'field:rows.3.a' }, value: 'typed', defaultValue: '' })
  const capture = captureFormState(new FakeRoot({ rows, title: 't' }, [dirty]), [], restoreLimits())
  assert.deepEqual(capture.truncated, [])
  assert.equal(capture.updates[0].path, 'field:rows')
  assert.equal(capture.updates[0].value.length, 30)
  assert.equal(capture.updates[0].value[3].a, 'typed')
  assert.deepEqual(capture.updates[0].value[9], rows[9])

  const tight = captureFormState(new FakeRoot({ rows, title: 't' }, []), [], restoreLimits(128, 256))
  assert.deepEqual(tight.updates, [{ path: 'field:title', value: 't' }])
  assert.deepEqual(tight.truncated, ['field:rows'])
})

test('dirty item paths into arrays the snapshot lacks stay single paths for the server to resolve', () => {
  const dirty = new FakeInput({ dataset: { livecellRestore: 'field:members.3.name' }, value: 'Grace', defaultValue: '' })
  const capture = captureFormState(new FakeRoot({ title: 't' }, [dirty]), [{ path: 'field:tags.1', value: 'b' }], restoreLimits())
  assert.deepEqual(capture.updates, [
    { path: 'field:members.3.name', value: 'Grace' },
    { path: 'field:tags.1', value: 'b' },
    { path: 'field:title', value: 't' },
  ])
})

test('identity-addressed dirty paths follow the whole array they address instead of rewriting it', () => {
  const items = [{ $ref: { key: 'a' } }, { $ref: { key: 'b' }, note: 'old' }]
  const dirty = new FakeInput({ dataset: { livecellRestore: 'field:items.@b.note' }, value: 'typed', defaultValue: '' })
  const capture = captureFormState(new FakeRoot({ items }, [dirty]), [{ path: 'field:items.@a.note', value: 'pending' }], restoreLimits())
  assert.deepEqual(capture.updates, [
    { path: 'field:items', value: items },
    { path: 'field:items.@a.note', value: 'pending' },
    { path: 'field:items.@b.note', value: 'typed' },
  ])
})

test('setPath leaves identity segments to the server and snapshot keys starting with @ stay inside their parent', () => {
  const store = { items: [{ id: 3 }] }
  assert.equal(setPath(store, 'items.@3.note', 'x'), store)
  assert.deepEqual(store, { items: [{ id: 3 }] })
  const capture = captureFormState(new FakeRoot({ form: { '@type': 'card', name: 'n' } }, []), [], restoreLimits())
  assert.deepEqual(capture.updates, [{ path: 'field:form', value: { '@type': 'card', name: 'n' } }])
})

test('capture replays arrays of arrays, mixed arrays and empty-object items whole', () => {
  const snapshot = {
    rows: [['a', 'b'], ['c']],
    mixed: [{ id: 1, a: 1 }, 's'],
    holes: [{ a: 1 }, {}],
  }
  const dirty = new FakeInput({ dataset: { livecellRestore: 'field:rows.1' }, value: 'typed', defaultValue: '' })
  const capture = captureFormState(new FakeRoot(snapshot, [dirty]), [], restoreLimits(1, 4096))
  assert.deepEqual(capture.updates, [{ path: 'field:rows', value: [['a', 'b'], 'typed'] }], 'whole-value entry holding a dirty path keeps priority')

  const full = captureFormState(new FakeRoot(snapshot, []), [], restoreLimits())
  assert.deepEqual(
    full.updates.map((update) => update.path),
    ['field:holes', 'field:mixed', 'field:rows'],
  )
  const rebuilt = full.updates.reduce((store, update) => setPath(store, update.path.slice('field:'.length), update.value), {})
  assert.deepEqual(rebuilt, snapshot)
})

test('capture replays records whose keys are not plain path segments whole', () => {
  const snapshot = {
    prices: { 10000: 5 },
    labels: { 'v1.2': 'x' },
    ids: { 3: 'c' },
    form: { name: 'n', meta: { 'a.b': 1 } },
    7: { a: 1 },
    'x.y': 'dropped',
    $ref: 'dropped',
  }
  const capture = captureFormState(new FakeRoot(snapshot, []), [], restoreLimits())
  assert.deepEqual(capture.updates, [
    { path: 'field:7', value: { a: 1 } },
    { path: 'field:form.meta', value: { 'a.b': 1 } },
    { path: 'field:form.name', value: 'n' },
    { path: 'field:ids', value: { 3: 'c' } },
    { path: 'field:labels', value: { 'v1.2': 'x' } },
    { path: 'field:prices', value: { 10000: 5 } },
  ])
  const deep = Array.from({ length: 33 }, (_, index) => 'k' + index)
  const nested = deep.reduceRight((value, key) => ({ [key]: value }), 'leaf')
  const bounded = captureFormState(new FakeRoot(nested, []), [], restoreLimits())
  assert.equal(bounded.updates.length, 1)
  assert.equal(bounded.updates[0].path, 'field:' + deep.slice(0, 32).join('.'))
  assert.deepEqual(bounded.updates[0].value, { k32: 'leaf' })
})

test('capture truncates by operations and request bytes with dirty paths first', () => {
  const dirty = new FakeInput({ dataset: { livecellRestore: 'field:query' }, value: 'keep-me', defaultValue: '' })
  const root = new FakeRoot({ alpha: 'a', beta: 'b', gamma: 'c' }, [dirty])
  const capture = captureFormState(root, [], restoreLimits(2, 4096))
  assert.deepEqual(capture.updates, [
    { path: 'field:query', value: 'keep-me' },
    { path: 'field:alpha', value: 'a' },
  ])
  assert.deepEqual(capture.truncated, ['field:beta', 'field:gamma'])
  const byteCapped = captureFormState(new FakeRoot({ big: 'x'.repeat(200) }, []), [], restoreLimits(16, 64))
  assert.deepEqual(byteCapped.updates, [])
  assert.deepEqual(byteCapped.truncated, ['field:big'])
})

test('capture gives debounce pending values top priority', () => {
  const root = new FakeRoot({ query: 'stale' }, [])
  const capture = captureFormState(root, [{ path: 'field:query', value: 'typed-now' }], restoreLimits())
  assert.deepEqual(capture.updates, [{ path: 'field:query', value: 'typed-now' }])
})

test('restore limits fall back to safe defaults and derive the byte budget', () => {
  assert.deepEqual(restoreLimits(), { operations: 128, requestBytes: 48 * 1024 })
  assert.deepEqual(restoreLimits(64, 65536), { operations: 64, requestBytes: 49152 })
  assert.deepEqual(restoreLimits(Number.NaN, -1), { operations: 128, requestBytes: 48 * 1024 })
})

test('capture surfaces the server side store truncation marker on the page region', () => {
  const root = new FakeRoot({ name: 'alice' }, [])
  const lookup = root.querySelector.bind(root)
  root.querySelector = (selector) => (selector === '[data-livecell-store-truncated]' ? { id: 'lc-page-a' } : lookup(selector))
  const capture = captureFormState(root, [], restoreLimits())
  assert.equal(capture.storeTruncated, true)
  assert.deepEqual(capture.updates, [{ path: 'field:name', value: 'alice' }])
  const intact = captureFormState(new FakeRoot({ name: 'alice' }, []), [], restoreLimits())
  assert.equal(intact.storeTruncated, false)
})
