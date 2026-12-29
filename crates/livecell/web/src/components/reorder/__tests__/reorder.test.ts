import { afterEach, expect, it, vi } from 'vite-plus/test'
import { fake } from '#tests/fake'
import type { KxedBrowser, KxedDirectiveHandler } from '#runtime/behavior/contract'
import { reorderPlugin } from '../reorder'

const said = vi.hoisted((): string[] => [])
vi.mock('#runtime/ui/announce', () => ({ announce: (message: string) => said.push(message) }))
vi.mock('#runtime/ui/announce-results', () => ({ movedText: (position: number) => `moved ${position}` }))

afterEach(() => {
  vi.unstubAllGlobals()
})

interface Outer {
  closest(selector: string): Row | null
}

class Row {
  container: object
  parentElement: Outer | null
  dataset: Record<string, string>

  constructor(container: object, index: number, key: string, parentElement: Outer | null = null) {
    this.container = container
    this.parentElement = parentElement
    this.dataset = { livecellReorderIndex: String(index), livecellReorderKey: key }
  }
  getAttribute(name: string): string | null {
    return name === 'draggable' ? 'true' : null
  }
  closest(selector: string): object | null {
    if (selector === '[data-livecell-reorder-index]') return this
    return selector === '[data-livecell-reorder]' ? this.container : null
  }
}

// 表单行本身不可拖，行内元素沿 closest 找到所在行，只有手柄匹配手柄选择器。
class Inside {
  row: Row
  dataset: Record<string, string>
  clicks: Record<string, string>[] = []

  constructor(row: Row, params?: string) {
    this.row = row
    this.dataset = params ? { livecellReorderParams: params } : {}
  }
  closest(selector: string): object | null {
    if (selector === '[data-livecell-reorder-params]') return this.dataset.livecellReorderParams ? this : null
    return this.row.closest(selector)
  }
  click() {
    this.clicks.push({ ...this.dataset })
  }
}

class FormRow extends Row {
  override getAttribute() {
    return null
  }
  getBoundingClientRect() {
    return { left: 0, top: 0 }
  }
}

function mountReorder() {
  vi.stubGlobal('Element', Object)
  let handler: KxedDirectiveHandler = () => {}
  const calls: [string, unknown][] = []
  reorderPlugin.setup(
    fake<KxedBrowser>({
      directive(name: string, events: string[], callback: KxedDirectiveHandler) {
        if (name === 'moved') return () => {}
        expect(name).toBe('reorder')
        expect(events).toStrictEqual(['dragstart', 'dragover', 'dragleave', 'drop', 'dragend'])
        handler = callback
        return () => {}
      },
      request: { call: (method: string, params: unknown) => (calls.push([method, params]), Promise.resolve()) },
    }),
  )
  const table = {}
  const rows = ['a', 'b', 'c'].map((key, index) => new Row(table, index, key))
  const fire = (type: string, target: object, container: object = table) => {
    const event = { type, target, prevented: false, dataTransfer: { setData() {} }, preventDefault: () => (event.prevented = true) }
    handler(fake<HTMLElement>(container), fake<Event>(event), '$table.reorder')
    return event
  }
  return { calls, fire, rows, table }
}

it('放下时用拖动行下标、落点下标与键调用声明的动作', () => {
  const { calls, fire, rows } = mountReorder()
  const foreign = new Row({}, 1, 'x')
  fire('dragstart', rows[0])
  expect(fire('dragover', rows[2]).prevented).toBe(true)
  fire('drop', foreign, foreign.container)
  fire('drop', rows[2])
  fire('drop', rows[2])
  expect(calls).toStrictEqual([['$table.reorder', [0, 2, 'a']]])
})

it('拖动重排后念出新位置', async () => {
  const { fire, rows } = mountReorder()
  said.length = 0
  fire('dragstart', rows[0])
  fire('drop', rows[2])
  await vi.waitFor(() => expect(said).toStrictEqual(['moved 3']))
})

it('拖动时标记被拖行与将要落下的一侧', () => {
  const { fire, rows } = mountReorder()
  fire('dragstart', rows[1])
  expect(rows[1].dataset.kxedDragging).toBe('true')
  fire('dragover', rows[2])
  expect(rows[2].dataset.kxedDropPosition).toBe('after')
  fire('dragover', rows[0])
  expect(rows[0].dataset.kxedDropPosition).toBe('before')
  expect(rows[2].dataset.kxedDropPosition, '落点只留在当前悬停的行上').toBe(undefined)
  fire('dragover', rows[1])
  expect(rows[0].dataset.kxedDropPosition, '回到被拖行本身不画落点').toBe(undefined)
  expect(rows[1].dataset.kxedDropPosition).toBe(undefined)
})

it('离开、放下与结束拖动时清掉全部标记', () => {
  const { fire, rows } = mountReorder()
  fire('dragstart', rows[0])
  fire('dragover', rows[1])
  fire('dragleave', rows[1])
  expect(rows[1].dataset.kxedDropPosition).toBe(undefined)
  fire('dragover', rows[2])
  fire('drop', rows[2])
  expect(rows[0].dataset.kxedDragging).toBe(undefined)
  expect(rows[2].dataset.kxedDropPosition).toBe(undefined)

  fire('dragstart', rows[2])
  fire('dragover', rows[0])
  fire('dragend', rows[2])
  expect(rows[2].dataset.kxedDragging).toBe(undefined)
  expect(rows[0].dataset.kxedDropPosition).toBe(undefined)
})

it('拖手柄移动表单行时，带着移动偏移点击手柄', () => {
  const { calls, fire, table } = mountReorder()
  const rows = [0, 1, 2].map((index) => new FormRow(table, index, ''))
  const handle = new Inside(rows[2], '["lines",2,0,{"id":"c"}]')
  fire('dragstart', new Inside(rows[2]))
  expect(fire('dragover', rows[0]).prevented, '手柄之外起拖不算拖行').toBe(false)

  fire('dragstart', handle)
  // 嵌套列表里的行：容器是内层的，它没有匹配起拖容器的下标，落点向外层行找。
  const inner = {}
  const nested = new FormRow(inner, 1, '', { closest: () => rows[0] })
  expect(fire('dragover', nested, inner).prevented).toBe(true)
  expect(rows[0].dataset.kxedDropPosition).toBe('before')
  fire('drop', nested, inner)

  expect(handle.clicks).toStrictEqual([{ livecellReorderParams: '["lines",2,0,{"id":"c"}]', livecellClick: '$table.reorder', livecellParams: '["lines",2,-2,{"id":"c"}]' }])
  expect(Object.keys(handle.dataset)).toStrictEqual(['livecellReorderParams'])
  expect(calls).toStrictEqual([])
})
