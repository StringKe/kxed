import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { decodeWireResponse } from '../../src/protocol/response.ts'
import { launchBrowser, openPage } from './support/real-browser.mjs'

let browser
beforeAll(async () => {
  browser = await launchBrowser()
})
afterAll(async () => {
  await browser?.close()
})

function decode(seq, ops) {
  const frame = { base_seq: seq, next_seq: seq + 1, templates: [], ops }
  const effect = { kind: 'patch', target: 'grid', frame }
  const json = JSON.stringify({ version: 1, page: 'pg', revision: seq + 1, assets: [], effects: [effect] })
  return decodeWireResponse(JSON.parse(json)).effects[0].frame
}

test('补丁响应按整数类型保留边界行键，拒绝越界值和不精确的数字', () => {
  const parse = (key) => decode(0, [{ KeyedList: { slot: 0, ops: [{ Remove: { key } }] } }]).ops[0].KeyedList.ops[0].Remove.key
  assert.deepEqual(parse({ UInt: 0 }), { UInt: 0 })
  for (const [tag, min, max] of [
    ['UInt', 0n, 2n ** 64n - 1n],
    ['Int', -(2n ** 63n), 2n ** 63n - 1n],
  ]) {
    for (const boundary of [min, -(2n ** 53n), 0n, 2n ** 53n, max]) {
      for (let n = boundary - 3n; n <= boundary + 3n; n++) {
        for (const value of [String(n), Number(n)]) {
          const key = { [tag]: value }
          if (min <= n && n <= max && (typeof value === 'string' || Number.isSafeInteger(value))) {
            assert.deepEqual(parse(key), key)
          } else {
            assert.throws(() => parse(key), undefined, JSON.stringify(key))
          }
        }
      }
    }
  }
})

const body = '<table><tbody><!--kx:b:0--><!--/kx:b:0--></tbody></table>'
const escape = (text) => text.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;').replaceAll('"', '&quot;')

function render({ id, title, cells }) {
  return `<tr data-kx-s="0" data-id="${id}" title="${escape(title)}">${cells.map((text) => `<td><!--kx:t-->${escape(text)}<!--/kx:t--></td>`).join('')}</tr>`
}

function frames(seed) {
  const rows = []
  const history = []
  const pick = (size) => {
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0
    return Math.floor((seed / 2 ** 32) * size)
  }
  const texts = ['', '<空> & "🚀"', 'A > B', '中文', '0', '\n', 'x &amp; y']
  const text = () => texts[pick(texts.length)]
  const make = (id, key) => ({ id, key, title: text(), cells: [text(), text()] })
  let id = 0
  function change() {
    const from = pick(rows.length)
    const action = rows.length === 0 ? 0 : pick(5)
    if (action === 0 || action === 1) {
      id++
      const key = [{ UInt: id }, { Int: String(-id) }, { UInt: String(2n ** 53n + BigInt(id)) }, { Str: `行${id}` }][id % 4]
      const row = action === 0 ? make(id, key) : rows.splice(from, 1)[0]
      const to = pick(rows.length + 1)
      const before_key = rows[to]?.key ?? null
      rows.splice(to, 0, row)
      if (action === 0) return { InsertBefore: { key, before_key, html: render(row) } }
      return { MoveBefore: { key: row.key, before_key } }
    }
    const row = rows[from]
    const { key } = row
    if (action === 2) {
      rows.splice(from, 1)
      return { Remove: { key } }
    }
    if (action === 3) {
      rows[from] = make(row.id, key)
      return { Replace: { key, html: render(rows[from]) } }
    }
    const slot = pick(3)
    const value = text()
    if (slot === 0) {
      row.title = value
      return { Patch: { key, ops: [{ SetAttr: { slot, name: 'title', value } }] } }
    }
    row.cells[slot - 1] = value
    return { Patch: { key, ops: [{ SetText: { slot, text: value } }] } }
  }
  for (let seq = 0; seq < 48; seq++) {
    const ops = Array.from({ length: pick(5) + 1 }, change)
    history.push({ frame: decode(seq, [{ KeyedList: { slot: 0, ops } }]), rows: structuredClone(rows) })
  }
  return history
}

test('同帧增删、移动、替换与局部更新后的表格逐帧等于完整重绘', async () => {
  const opened = await openPage(browser, `<div id="grid">${body}</div>`)
  try {
    for (const seed of [0x5b4c13bb, 0xd98620fa, 0x1b2091e9, 0x2cb51fb0]) {
      const diff = await opened.page.evaluate(
        ({ body, history }) => {
          const root = document.getElementById('grid')
          root.innerHTML = body
          const patcher = window.Kxed.viewPatcher(root)
          for (const { frame, rows } of history) {
            const result = patcher.applyFrame(frame)
            const table = document.createElement('table')
            const section = table.createTBody()
            for (const { id, title, cells } of rows) {
              const tr = section.insertRow()
              tr.dataset.kxS = '0'
              tr.dataset.id = id
              tr.title = title
              for (const text of cells) tr.insertCell().textContent = text
            }
            const actual = root.innerHTML.replace(/<!--.*?-->/gs, '')
            if (!result.ok || patcher.lastAppliedSeq !== frame.next_seq || actual !== table.outerHTML) {
              return { frame, result, actual, expected: table.outerHTML }
            }
          }
          return null
        },
        { body, history: frames(seed) },
      )
      assert.deepEqual(diff, null, `seed=${seed} ${JSON.stringify(diff)}`)
    }
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})

test('坏补丁不会留下半帧，完整同步后再次接收增量帧', async () => {
  const opened = await openPage(browser, '<div id="grid"><p><!--kx:t-->0<!--/kx:t--></p></div>')
  try {
    const cycles = Array.from({ length: 32 }, (_, i) => {
      const seq = i * 2
      const prefix = Array.from({ length: (i % 8) + 1 }, (_, j) => ({ SetText: { slot: 0, text: `${i}:${j}` } }))
      const bad = { SetText: { slot: 1 + i, text: 'bad' } }
      prefix.splice(i % (prefix.length + 1), 0, bad)
      return [decode(seq, prefix), decode(seq, [{ SetText: { slot: 0, text: 'stale' } }]), decode(seq, [{ FullSync: { html: `<p><!--kx:t-->${seq + 1}<!--/kx:t--></p>` } }]), decode(seq + 1, [{ SetText: { slot: 0, text: String(seq + 2) } }])]
    })
    const observed = await opened.page.evaluate((cycles) => {
      const root = document.getElementById('grid')
      const patcher = window.Kxed.viewPatcher(root)
      return cycles.map((frames) =>
        frames.map((frame) => {
          const result = patcher.applyFrame(frame)
          return [result.ok ? 'ok' : result.reason, patcher.lastAppliedSeq, root.textContent]
        }),
      )
    }, cycles)
    for (const [i, states] of observed.entries()) {
      const seq = i * 2
      assert.deepEqual(states, [
        ['op_failed', seq, String(seq)],
        ['desynced', seq, String(seq)],
        ['ok', seq + 1, String(seq + 1)],
        ['ok', seq + 2, String(seq + 2)],
      ])
    }
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
