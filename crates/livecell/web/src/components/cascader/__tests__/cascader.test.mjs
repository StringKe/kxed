import { expect, it } from 'vite-plus/test'
import { cascaderPlugin, cascaderRequest } from '../cascader'

it('级联的展开与选中在同一个请求里发送', () => {
  expect(cascaderRequest('region', { kxedPath: '["zj"]', kxedExpand: '' })).toStrictEqual({
    updates: [{ path: 'field:region:active', value: ['zj'] }],
    calls: [],
  })
  expect(cascaderRequest('region', { kxedPath: '["zj"]', kxedExpand: '', kxedPick: '["zj"]' })).toStrictEqual({
    updates: [{ path: 'field:region:active', value: ['zj'] }],
    calls: [{ method: '$field.select', params: ['region', ['zj']] }],
  })
  expect(cascaderRequest('region', { kxedPath: '["zj"]', kxedExpand: '' }, '[["zj","hz"]]')).toStrictEqual({
    updates: [],
    calls: [{ method: '$field.select', params: ['region', [['zj', 'hz']]] }],
  })
  expect(cascaderRequest('region', { kxedPath: '["zj"]' })).toBe(null)
  expect(cascaderRequest('', { kxedPath: '["zj"]', kxedPick: '["zj"]' })).toBe(null)
})

it('点击选项时插件按该选项组装批量请求并发送', async () => {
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
  expect(batches).toStrictEqual([{ updates: [], calls: [{ method: '$field.select', params: ['region', ['zj', 'hz']] }] }])

  option.attributes['aria-disabled'] = 'true'
  handler(root, { target: label })
  await Promise.resolve()
  expect(batches.length).toBe(1)
})
