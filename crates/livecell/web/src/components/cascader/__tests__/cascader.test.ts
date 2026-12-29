import { expect, it, vi } from 'vite-plus/test'
import { fake } from '#tests/fake'
import type { KxedBrowser, KxedDirectiveHandler } from '#runtime/behavior/contract'
import type { KxedMutationRequest } from '#runtime/protocol/index'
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
    dataset: Record<string, string | undefined>
    parent: FakeElement | null
    attributes: Record<string, string> = {}
    declare contains?: () => boolean

    constructor(dataset: Record<string, string | undefined>, parent: FakeElement | null = null) {
      this.dataset = dataset
      this.parent = parent
    }
    closest(selector: string) {
      const name = selector.slice('[data-'.length, -1).replace(/-([a-z])/g, (_, letter: string) => letter.toUpperCase())
      for (let node: FakeElement | null = this; node; node = node.parent) if (name in node.dataset) return node
      return null
    }
    getAttribute(name: string) {
      return this.attributes[name] ?? null
    }
  }
  vi.stubGlobal('Element', FakeElement)
  const root = new FakeElement({ livecellCascader: 'region' })
  root.contains = () => true
  const option = new FakeElement({ kxedPath: '["zj","hz"]', kxedPick: '["zj","hz"]' }, root)
  const label = new FakeElement({}, option)
  const batches: KxedMutationRequest[] = []
  let handle: KxedDirectiveHandler = () => {}
  cascaderPlugin.setup(
    fake<KxedBrowser>({
      directive: (_name: string, _events: string[], callback: KxedDirectiveHandler) => ((handle = callback), () => {}),
      request: { batch: async (request: KxedMutationRequest) => batches.push(request) },
    }),
  )
  const handler = (element: FakeElement, event: { type?: string; target: FakeElement }) => handle(fake<HTMLElement>(element), fake<Event>(event), '')
  handler(root, { target: label })
  await Promise.resolve()
  expect(batches).toStrictEqual([{ updates: [], calls: [{ method: '$field.select', params: ['region', ['zj', 'hz']] }] }])

  // 右方向键发来的 kxed-expand 只展开，不带选中。
  handler(root, { type: 'kxed-expand', target: option })
  await Promise.resolve()
  expect(batches.at(-1)).toStrictEqual({ updates: [{ path: 'field:region:active', value: ['zj', 'hz'] }], calls: [] })

  option.attributes['aria-disabled'] = 'true'
  handler(root, { target: label })
  await Promise.resolve()
  expect(batches.length).toBe(2)
})
