import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { cascaderPlugin, cascaderRequest } from '../cascader'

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
