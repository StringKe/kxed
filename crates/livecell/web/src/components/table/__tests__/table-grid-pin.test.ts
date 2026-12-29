import { expect, it, vi } from 'vite-plus/test'
import { fake } from '#tests/fake'
import { syncPinnedColumns } from '../table-grid-pin'

interface FakeCellOptions {
  tagName?: string
  pin?: string | null
  width?: number
  visible?: boolean
  log: string[]
}

class FakeCell {
  readonly #visible: boolean
  readonly #log: string[]
  readonly #attrs = new Map<string, string>()
  readonly #props = new Map<string, string>()
  tagName: string
  colSpan = 1
  rowSpan = 1
  offsetWidth: number
  style = {
    getPropertyValue: (name: string) => this.#props.get(name) ?? '',
    setProperty: (name: string, value: string) => {
      this.#log.push(`write:style:${name}`)
      this.#props.set(name, value)
    },
    removeProperty: (name: string) => {
      this.#log.push(`write:removeStyle:${name}`)
      this.#props.delete(name)
    },
  }

  constructor({ tagName = 'TD', pin = null, width = 100, visible = true, log }: FakeCellOptions) {
    this.tagName = tagName
    this.offsetWidth = width
    this.#visible = visible
    this.#log = log
    if (pin !== null) this.#attrs.set('data-pin', pin)
  }

  getAttribute(name: string) {
    return this.#attrs.get(name) ?? null
  }

  hasAttribute(name: string) {
    return this.#attrs.has(name)
  }

  setAttribute(name: string, value: string) {
    this.#log.push(`write:attr:${name}`)
    this.#attrs.set(name, value)
  }

  removeAttribute(name: string) {
    this.#log.push(`write:removeAttr:${name}`)
    this.#attrs.delete(name)
  }

  getClientRects() {
    this.#log.push('read:getClientRects')
    return this.#visible ? [{ width: this.offsetWidth, height: 32 }] : []
  }

  getBoundingClientRect() {
    this.#log.push('read:getBoundingClientRect')
    return { width: this.#visible ? this.offsetWidth : 0, height: this.#visible ? 32 : 0 }
  }
}

function createFakeCell(options: FakeCellOptions) {
  return new FakeCell(options)
}

function createFakeTable(rowsData: FakeCell[][], { headRows = 1, log = [] }: { headRows?: number; log?: string[] } = {}) {
  const rows = rowsData.map((cells) => ({
    children: cells,
    getBoundingClientRect() {
      log.push('read:row')
      return { width: 300, height: 32 }
    },
  }))
  return fake<HTMLTableElement>({
    tHead: { rows: rows.slice(0, headRows) },
    tBodies: [{ rows: rows.slice(headRows) }],
    tFoot: null,
    style: {
      getPropertyValue: () => '',
      setProperty: (name: string) => log.push(`write:table:${name}`),
    },
    closest() {
      return null
    },
    querySelector(selector: string) {
      if (selector !== '[data-pin]') return null
      for (const row of rows) {
        for (const cell of row.children) {
          if (cell.hasAttribute('data-pin')) return cell
        }
      }
      return null
    },
  })
}

it('syncPinnedColumns 把布局读取全部排在 DOM 写入之前，中间不穿插强制回流', () => {
  const log: string[] = []
  vi.stubGlobal('HTMLElement', FakeCell)
  vi.stubGlobal('window', {
    getComputedStyle() {
      log.push('read:getComputedStyle')
      return { display: 'table-cell' }
    },
  })

  const h0 = createFakeCell({ tagName: 'TH', pin: 'start', width: 60, log })
  const h1 = createFakeCell({ tagName: 'TH', pin: 'start', width: 110, log })
  const h2 = createFakeCell({ tagName: 'TH', pin: null, width: 200, log })
  const h3 = createFakeCell({ tagName: 'TH', pin: 'end', width: 80, log })
  const r0 = createFakeCell({ tagName: 'TD', pin: 'start', width: 60, log })
  const r1 = createFakeCell({ tagName: 'TD', pin: 'start', width: 110, log })
  const r2 = createFakeCell({ tagName: 'TD', pin: null, width: 200, log })
  const r3 = createFakeCell({ tagName: 'TD', pin: 'end', width: 80, log })
  const table = createFakeTable([
    [h0, h1, h2, h3],
    [r0, r1, r2, r3],
  ])

  syncPinnedColumns(table)

  const firstWrite = log.findIndex((entry) => entry.startsWith('write:'))
  expect(firstWrite > 0, '写入之前应先有布局读取').toBeTruthy()
  const readsAfterWrite = log.slice(firstWrite).filter((entry) => entry.startsWith('read:'))
  expect(readsAfterWrite, '写入阶段不得触发布局读取或强制回流').toStrictEqual([])

  expect(h0.style.getPropertyValue('--kxed-pin-offset')).toBe('')
  expect(h1.style.getPropertyValue('--kxed-pin-offset')).toBe('60px')
  expect(h1.getAttribute('data-pin-edge')).toBe('start')
  expect(r1.style.getPropertyValue('--kxed-pin-offset')).toBe('60px')
  expect(h3.style.getPropertyValue('--kxed-pin-offset')).toBe('')
  expect(h3.getAttribute('data-pin-edge')).toBe('end')

  // Removing all pins from a previously pinned table still cleans up old offsets and edges.
  log.length = 0
  for (const cell of [h0, h1, h3, r0, r1, r3]) cell.removeAttribute('data-pin')
  log.length = 0
  syncPinnedColumns(table)
  expect(h1.style.getPropertyValue('--kxed-pin-offset')).toBe('')
  expect(h1.getAttribute('data-pin-edge')).toBe(null)
  expect(r1.style.getPropertyValue('--kxed-pin-offset')).toBe('')
})

it('表格没有固定列、也没有遗留的固定偏移时，syncPinnedColumns 直接返回', () => {
  const log: string[] = []
  vi.stubGlobal('HTMLElement', FakeCell)
  vi.stubGlobal('window', {
    getComputedStyle() {
      log.push('read:getComputedStyle')
      return { display: 'table-cell' }
    },
  })

  for (const headRows of [1, 2]) {
    const cells = () => [createFakeCell({ pin: null, width: 120, log }), createFakeCell({ pin: null, width: 180, log })]
    syncPinnedColumns(createFakeTable([cells(), cells(), cells()], { headRows, log }))
    expect(log, `${headRows} 行表头、无固定列且无遗留偏移的表格应零读取、零写入`).toStrictEqual([])
  }
})
