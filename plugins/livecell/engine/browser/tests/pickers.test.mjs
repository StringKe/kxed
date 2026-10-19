import assert from 'node:assert/strict'
import { test, vi } from 'vite-plus/test'
import { cascaderPlugin, cascaderRequest } from '../extensions/cascader.ts'
import { comboboxPlugin, stepIndex } from '../extensions/combobox.ts'
import { insertMention, mentionToken } from '../extensions/mentions.ts'
import { lastRemovable, tagRemovePlugin } from '../extensions/tag-remove.ts'
import { transferNext } from '../extensions/transfer.ts'

test('combobox steps wrap around and start from the edge that matches the key', () => {
  assert.equal(stepIndex(-1, 3, 'ArrowDown'), 0)
  assert.equal(stepIndex(-1, 3, 'ArrowUp'), 2)
  assert.equal(stepIndex(2, 3, 'ArrowDown'), 0)
  assert.equal(stepIndex(0, 3, 'ArrowUp'), 2)
  assert.equal(stepIndex(1, 3, 'Home'), 0)
  assert.equal(stepIndex(1, 3, 'End'), 2)
  assert.equal(stepIndex(-1, 0, 'ArrowDown'), -1)
})

test('mention token only starts at a configured prefix after whitespace', () => {
  assert.deepEqual(mentionToken('hi @al', 6, '@#'), { start: 3, query: '@al' })
  assert.deepEqual(mentionToken('#to', 3, '@#'), { start: 0, query: '#to' })
  assert.equal(mentionToken('mail a@b', 8, '@'), null)
  assert.equal(mentionToken('hi @al ', 7, '@'), null)
  assert.equal(mentionToken('hi @al', 6, '#'), null)
})

test('inserting a mention replaces the query at the caret and keeps the tail', () => {
  const token = mentionToken('hi @al tail', 6, '@')
  assert.deepEqual(insertMention('hi @al tail', token, 6, 'alice'), { text: 'hi @alice  tail', caret: 10 })
})

test('transfer moves add missing ids in pick order and removals keep the rest in place', () => {
  assert.deepEqual(transferNext(['a'], ['c', 'a', 'b', 'c'], 'target'), ['a', 'c', 'b'])
  assert.deepEqual(transferNext(['a', 'b', 'c'], ['b'], 'source'), ['a', 'c'])
  assert.deepEqual(transferNext([], [], 'target'), [])
})

test('cascader expansion and selection travel in one request', () => {
  assert.deepEqual(cascaderRequest('region', { kxedPath: '["zj"]', kxedExpand: '' }), {
    updates: [{ path: 'field:region:active', value: ['zj'] }],
    calls: [],
  })
  assert.deepEqual(cascaderRequest('region', { kxedPath: '["zj"]', kxedExpand: '', kxedPick: '["zj"]' }), {
    updates: [{ path: 'field:region:active', value: ['zj'] }],
    calls: [{ method: '$field.select', params: ['region', ['zj']] }],
  })
  assert.deepEqual(cascaderRequest('region', { kxedPath: '["zj"]', kxedExpand: '' }, '[["zj","hz"]]'), {
    updates: [],
    calls: [{ method: '$field.select', params: ['region', [['zj', 'hz']]] }],
  })
  assert.equal(cascaderRequest('region', { kxedPath: '["zj"]' }), null)
  assert.equal(cascaderRequest('', { kxedPath: '["zj"]', kxedPick: '["zj"]' }), null)
})

test('cascader plugin sends the batch built from the clicked option', async () => {
  class FakeElement {
    constructor(dataset, parent = null) {
      this.dataset = dataset
      this.parent = parent
      this.attributes = {}
    }
    closest(selector) {
      const name = selector.slice('[data-'.length, -1).replace(/-([a-z])/g, (_, letter) => letter.toUpperCase())
      for (let node = this; node; node = node.parent) if (name in node.dataset) return node
      return null
    }
    getAttribute(name) {
      return this.attributes[name] ?? null
    }
  }
  globalThis.Element = FakeElement
  const root = new FakeElement({ livecellCascader: 'region' })
  root.contains = () => true
  const option = new FakeElement({ kxedPath: '["zj","hz"]', kxedPick: '["zj","hz"]' }, root)
  const label = new FakeElement({}, option)
  const batches = []
  let handler
  cascaderPlugin.setup({
    directive: (_name, _events, callback) => ((handler = callback), () => {}),
    request: { batch: async (request) => batches.push(request) },
  })
  handler(root, { target: label })
  await Promise.resolve()
  assert.deepEqual(batches, [{ updates: [], calls: [{ method: '$field.select', params: ['region', ['zj', 'hz']] }] }])

  option.attributes['aria-disabled'] = 'true'
  handler(root, { target: label })
  await Promise.resolve()
  assert.equal(batches.length, 1)
})

function fakeNode(id, extra = {}) {
  const attributes = new Map()
  return Object.assign(extra.base || {}, {
    id,
    hidden: false,
    style: { display: '' },
    dataset: {},
    getAttribute: (name) => (attributes.has(name) ? attributes.get(name) : null),
    setAttribute: (name, value) => attributes.set(name, String(value)),
    removeAttribute: (name) => attributes.delete(name),
    hasAttribute: (name) => attributes.has(name),
    closest: () => null,
    querySelector: () => null,
    querySelectorAll: () => [],
    ...extra.methods,
  })
}

test('combobox Enter picks only while x-show keeps the popup displayed', () => {
  class FakeInput {}
  vi.stubGlobal('HTMLInputElement', FakeInput)
  vi.stubGlobal('HTMLTextAreaElement', class {})
  const clicks = []
  const option = fakeNode('city-listbox-0', { methods: { click: () => clicks.push('city-listbox-0') } })
  const popup = fakeNode('city-listbox', {
    methods: {
      contains: (node) => node === option,
      querySelectorAll: (selector) => (selector === '[role="option"]' ? [option] : []),
    },
  })
  const control = fakeNode('city', { base: new FakeInput() })
  control.dataset.livecellCombobox = 'city-listbox'
  const nodes = { city: control, 'city-listbox': popup, 'city-listbox-0': option }
  vi.stubGlobal('document', { getElementById: (id) => nodes[id] || null })
  let keydown
  const dispose = comboboxPlugin.setup({
    directive: (_name, _events, callback) => ((keydown = callback), () => {}),
    hook: () => () => {},
  })
  const press = (key) => {
    let prevented = false
    keydown(control, { key, defaultPrevented: false, preventDefault: () => (prevented = true) })
    return prevented
  }

  assert.equal(press('ArrowDown'), true)
  assert.equal(control.getAttribute('aria-activedescendant'), 'city-listbox-0')
  popup.style.display = 'none'
  assert.equal(press('Enter'), false, 'x-show 收起的面板把 Enter 留给输入框')
  assert.deepEqual(clicks, [])
  popup.style.display = ''
  assert.equal(press('Enter'), true)
  assert.deepEqual(clicks, ['city-listbox-0'])
  dispose()
  vi.unstubAllGlobals()
})

test('Backspace on a picker trigger clicks the last enabled tag remove key and nothing else', () => {
  const clicks = []
  const key = (name, disabled = false) => ({ hasAttribute: (attribute) => attribute === 'disabled' && disabled, click: () => clicks.push(name) })
  const tags = { querySelectorAll: (selector) => (selector === '.kxed-tag-close' ? [key('asia'), key('europe'), key('locked', true)] : []) }
  vi.stubGlobal('document', { getElementById: (id) => (id === 'region-tags' ? tags : null), addEventListener: () => {}, removeEventListener: () => {} })
  const trigger = { id: 'region' }
  let keydown
  tagRemovePlugin.setup({ directive: (_name, _events, callback) => ((keydown = callback), () => {}), hook: () => () => {} })
  const press = (event) => {
    let prevented = false
    keydown(trigger, { key: 'Backspace', target: trigger, defaultPrevented: false, preventDefault: () => (prevented = true), ...event }, 'region-tags')
    return prevented
  }

  assert.equal(press({}), true)
  assert.deepEqual(clicks, ['europe'], '禁用的已选项跳过，删掉最后一个可移除的')
  assert.equal(press({ target: { id: 'region-search' } }), false, '树面板里的搜索框退格不删已选项')
  assert.equal(press({ key: 'Delete' }), false)
  assert.equal(press({ metaKey: true }), false)
  assert.deepEqual(clicks, ['europe'])
  assert.equal(lastRemovable(null), null)
  vi.unstubAllGlobals()
})
