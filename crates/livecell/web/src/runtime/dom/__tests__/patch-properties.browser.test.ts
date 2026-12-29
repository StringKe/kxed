import type { Browser } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { decodeWireResponse, type WireEffect, type WireKeyedPatchOp, type WireListKey, type WirePatchFrame, type WirePatchOp } from '#runtime/protocol/response'
import { defined } from '#tests/defined'
import { launchBrowser, openPage } from '#tests/real-browser'

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
})
afterAll(async () => {
  await browser?.close()
})

function decode(seq: number, ops: unknown[]) {
  const frame = { base_seq: seq, next_seq: seq + 1, templates: [], ops }
  const effect = { kind: 'patch', target: 'grid', frame }
  const json = JSON.stringify({ version: 1, page: 'pg', revision: seq + 1, assets: [], effects: [effect] })
  // 响应里只放了一个 patch effect。
  return (decodeWireResponse(JSON.parse(json)).effects[0] as Extract<WireEffect, { kind: 'patch' }>).frame
}

it('补丁响应按整数类型保留边界行键，拒绝越界值和不精确的数字', () => {
  const parse = (key: unknown) => {
    // 发进去的是单个 KeyedList 里的单个 Remove，解码通过后形状不变。
    const list = decode(0, [{ KeyedList: { slot: 0, ops: [{ Remove: { key } }] } }]).ops[0] as Extract<WirePatchOp, { KeyedList: unknown }>
    return (list.KeyedList.ops[0] as Extract<WireKeyedPatchOp, { Remove: unknown }>).Remove.key
  }
  expect(parse({ UInt: 0 })).toStrictEqual({ UInt: 0 })
  for (const [tag, min, max] of [
    ['UInt', 0n, 2n ** 64n - 1n],
    ['Int', -(2n ** 63n), 2n ** 63n - 1n],
  ] as const) {
    for (const boundary of [min, -(2n ** 53n), 0n, 2n ** 53n, max]) {
      for (let n = boundary - 3n; n <= boundary + 3n; n++) {
        for (const value of [String(n), Number(n)]) {
          const key = { [tag]: value }
          if (min <= n && n <= max && (typeof value === 'string' || Number.isSafeInteger(value))) {
            expect(parse(key)).toStrictEqual(key)
          } else {
            expect(() => parse(key), JSON.stringify(key)).toThrow()
          }
        }
      }
    }
  }
})

const body = '<table><tbody><!--kx:b:0--><!--/kx:b:0--></tbody></table>'
const escape = (text: string) => text.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;').replaceAll('"', '&quot;')

interface Row {
  id: number
  key: WireListKey
  title: string
  cells: string[]
}

function render({ id, title, cells }: Row) {
  return `<tr data-kx-s="0" data-id="${id}" title="${escape(title)}">${cells.map((text) => `<td><!--kx:t-->${escape(text)}<!--/kx:t--></td>`).join('')}</tr>`
}

function frames(seed: number) {
  const rows: Row[] = []
  const history: { frame: WirePatchFrame; rows: Row[] }[] = []
  const pick = (size: number) => {
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0
    return Math.floor((seed / 2 ** 32) * size)
  }
  const texts = ['', '<空> & "🚀"', 'A > B', '中文', '0', '\n', 'x &amp; y']
  const text = () => defined(texts[pick(texts.length)], '随机文本')
  const make = (id: number, key: WireListKey): Row => ({ id, key, title: text(), cells: [text(), text()] })
  let id = 0
  function change(): WireKeyedPatchOp {
    const from = pick(rows.length)
    const action = rows.length === 0 ? 0 : pick(5)
    if (action === 0 || action === 1) {
      id++
      const key = defined([{ UInt: id }, { Int: String(-id) }, { UInt: String(2n ** 53n + BigInt(id)) }, { Str: `行${id}` }][id % 4], '行键')
      const row = action === 0 ? make(id, key) : defined(rows.splice(from, 1)[0], '被移动的行')
      const to = pick(rows.length + 1)
      const before_key = rows[to]?.key ?? null
      rows.splice(to, 0, row)
      if (action === 0) return { InsertBefore: { key, before_key, html: render(row) } }
      return { MoveBefore: { key: row.key, before_key } }
    }
    const row = defined(rows[from], '选中的行')
    const { key } = row
    if (action === 2) {
      rows.splice(from, 1)
      return { Remove: { key } }
    }
    if (action === 3) {
      const next = make(row.id, key)
      rows[from] = next
      return { Replace: { key, html: render(next) } }
    }
    const slot = pick(3)
    const value = text()
    if (slot === 0) {
      row.title = value
      return { Patch: { key, ops: [{ SetAttr: { slot, name: 'title', value, force: false } }] } }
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

it('同帧增删、移动、替换与局部更新后的表格逐帧等于完整重绘', async () => {
  const opened = await openPage(browser, `<div id="grid">${body}</div>`)
  try {
    for (const seed of [0x5b4c13bb, 0xd98620fa, 0x1b2091e9, 0x2cb51fb0]) {
      const diff = await opened.page.evaluate(
        ({ body, history }) => {
          const root = window.element('#grid')
          root.innerHTML = body
          const patcher = window.defined(window.Kxed?.viewPatcher)(root)
          for (const { frame, rows } of history) {
            const result = patcher.applyFrame(frame)
            const table = document.createElement('table')
            const section = table.createTBody()
            for (const { id, title, cells } of rows) {
              const tr = section.insertRow()
              tr.dataset.kxS = '0'
              tr.dataset.id = String(id)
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
      expect(diff, `seed=${seed} ${JSON.stringify(diff)}`).toStrictEqual(null)
    }
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('坏补丁不会留下半帧，完整同步后再次接收增量帧', async () => {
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
      const root = window.element('#grid')
      const patcher = window.defined(window.Kxed?.viewPatcher)(root)
      return cycles.map((frames) =>
        frames.map((frame) => {
          const result = patcher.applyFrame(frame)
          return [result.ok ? 'ok' : result.reason, patcher.lastAppliedSeq, root.textContent]
        }),
      )
    }, cycles)
    for (const [i, states] of observed.entries()) {
      const seq = i * 2
      expect(states).toStrictEqual([
        ['op_failed', seq, String(seq)],
        ['desynced', seq, String(seq)],
        ['ok', seq + 1, String(seq + 1)],
        ['ok', seq + 2, String(seq + 2)],
      ])
    }
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
