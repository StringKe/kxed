import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { syncPinnedColumns } from '../table-grid-pin'

class FakeCell {
  constructor({ tagName = 'TD', pin = null, width = 100, visible = true, log }) {
    this.tagName = tagName
    this.colSpan = 1
    this.rowSpan = 1
    this.offsetWidth = width
    this._visible = visible
    this._log = log
    this._attrs = new Map()
    if (pin !== null) this._attrs.set('data-pin', pin)
    this._props = new Map()
    this.style = {
      getPropertyValue: (name) => this._props.get(name) ?? '',
      setProperty: (name, value) => {
        this._log.push(`write:style:${name}`)
        this._props.set(name, value)
      },
      removeProperty: (name) => {
        this._log.push(`write:removeStyle:${name}`)
        this._props.delete(name)
      },
    }
  }

  getAttribute(name) {
    return this._attrs.has(name) ? this._attrs.get(name) : null
  }

  hasAttribute(name) {
    return this._attrs.has(name)
  }

  setAttribute(name, value) {
    this._log.push(`write:attr:${name}`)
    this._attrs.set(name, value)
  }

  removeAttribute(name) {
    this._log.push(`write:removeAttr:${name}`)
    this._attrs.delete(name)
  }

  getClientRects() {
    this._log.push('read:getClientRects')
    return this._visible ? [{ width: this.offsetWidth, height: 32 }] : []
  }

  getBoundingClientRect() {
    this._log.push('read:getBoundingClientRect')
    return { width: this._visible ? this.offsetWidth : 0, height: this._visible ? 32 : 0 }
  }
}

function createFakeCell(options) {
  return new FakeCell(options)
}

function createFakeTable(rowsData, { headRows = 1, log = [] } = {}) {
  const rows = rowsData.map((cells) => ({
    children: cells,
    getBoundingClientRect() {
      log.push('read:row')
      return { width: 300, height: 32 }
    },
  }))
  return {
    tHead: { rows: rows.slice(0, headRows) },
    tBodies: [{ rows: rows.slice(headRows) }],
    tFoot: null,
    style: {
      getPropertyValue: () => '',
      setProperty: (name) => log.push(`write:table:${name}`),
    },
    closest() {
      return null
    },
    querySelector(selector) {
      if (selector !== '[data-pin]') return null
      for (const row of rows) {
        for (const cell of row.children) {
          if (cell.hasAttribute('data-pin')) return cell
        }
      }
      return null
    },
  }
}

test('syncPinnedColumns strictly separates layout reads from DOM writes with zero interleaved reflows', () => {
  const log = []
  globalThis.HTMLElement = FakeCell
  globalThis.window = {
    getComputedStyle() {
      log.push('read:getComputedStyle')
      return { display: 'table-cell' }
    },
  }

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
  assert.ok(firstWrite > 0, 'expected layout reads before writes')
  const readsAfterWrite = log.slice(firstWrite).filter((entry) => entry.startsWith('read:'))
  assert.deepEqual(readsAfterWrite, [], 'write phase must not trigger any layout reads / forced reflows')

  assert.equal(h0.style.getPropertyValue('--kxed-pin-offset'), '')
  assert.equal(h1.style.getPropertyValue('--kxed-pin-offset'), '60px')
  assert.equal(h1.getAttribute('data-pin-edge'), 'start')
  assert.equal(r1.style.getPropertyValue('--kxed-pin-offset'), '60px')
  assert.equal(h3.style.getPropertyValue('--kxed-pin-offset'), '')
  assert.equal(h3.getAttribute('data-pin-edge'), 'end')

  // Removing all pins from a previously pinned table still cleans up old offsets and edges.
  log.length = 0
  for (const cell of [h0, h1, h3, r0, r1, r3]) cell.removeAttribute('data-pin')
  log.length = 0
  syncPinnedColumns(table)
  assert.equal(h1.style.getPropertyValue('--kxed-pin-offset'), '')
  assert.equal(h1.getAttribute('data-pin-edge'), null)
  assert.equal(r1.style.getPropertyValue('--kxed-pin-offset'), '')
})

test('syncPinnedColumns returns early when a table has no pinned columns and no prior pin offsets', () => {
  const log = []
  globalThis.HTMLElement = FakeCell
  globalThis.window = {
    getComputedStyle() {
      log.push('read:getComputedStyle')
      return { display: 'table-cell' }
    },
  }

  for (const headRows of [1, 2]) {
    const cells = () => [createFakeCell({ pin: null, width: 120, log }), createFakeCell({ pin: null, width: 180, log })]
    syncPinnedColumns(createFakeTable([cells(), cells(), cells()], { headRows, log }))
    assert.deepEqual(log, [], `unpinned table with ${headRows} header rows and no prior pin offsets should do zero reads and zero writes`)
  }
})
