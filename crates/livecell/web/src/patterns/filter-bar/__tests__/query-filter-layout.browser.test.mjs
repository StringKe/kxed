import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const css = (...names) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const cell = (label, modifier = '') => `
  <div class="kxed-query-filter-cell ${modifier}">
    ${label && `<span class="kxed-query-filter-label">${label}</span>`}
    <div class="kxed-query-filter-control"><div class="kxed-input-wrap"><input class="kxed-input"></div></div>
  </div>`

// 占位文字超过一格放得下的长度时，服务端给搜索格加 -wide；复合筛选不出外层标签。
const search = cell('Search', 'kxed-query-filter-cell-search kxed-query-filter-cell-wide').replace('<input ', '<input placeholder="Search by name, phone number or email address" ')
const composite = cell('', 'kxed-query-filter-cell-composite')

const form = (attrs, labels, { width = '70rem', before = '', after = '' } = {}) => `
  <div style="width: ${width}">
    <div id="form" class="kxed-query-filter" ${attrs}>
      <div class="kxed-query-filter-main">
        <div class="kxed-query-filter-fields">${before}${labels.map((label) => cell(label)).join('')}${after}</div>
        <div id="actions" class="kxed-query-filter-actions"><button class="kxed-button">Query</button><button class="kxed-button">Reset</button></div>
      </div>
      <div class="kxed-query-filter-toggle-wrap"><button id="toggle" class="kxed-query-filter-toggle">Expand</button></div>
    </div>
  </div>`

const layout = (page) =>
  page.evaluate(() => {
    const fields = document.querySelector('.kxed-query-filter-fields').getBoundingClientRect()
    const box = (el) => {
      const rect = el.getBoundingClientRect()
      return { left: Math.round(rect.left - fields.left), right: Math.round(rect.right - fields.left), top: Math.round(rect.top), width: Math.round(rect.width) }
    }
    const cells = [...document.querySelectorAll('.kxed-query-filter-cell')]
    return { width: Math.round(fields.width), cells: cells.map(box), controls: cells.map((el) => box(el.querySelector('.kxed-query-filter-control'))) }
  })

async function within(body, run, viewport = { width: 1280, height: 800 }) {
  const opened = await openPage(browser, body, {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'input.css', 'components.css', 'filter-layout.css') } },
    viewport,
  })
  try {
    await run(opened.page)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
}

test('long filter labels wrap instead of being cut off', async () => {
  await within(form('data-kxed-expanded="false"', ['Telegram 用户 ID', 'Name', 'Status']), async (page) => {
    const clipped = await page.evaluate(() => [...document.querySelectorAll('.kxed-query-filter-label')].filter((el) => el.scrollWidth > el.clientWidth).length)
    assert.equal(clipped, 0)
  })
})

test('the action buttons keep one row and one size when the form expands', async () => {
  await within(form('data-kxed-expanded="false"', ['A', 'B', 'C']), async (page) => {
    const measure = () =>
      page.evaluate(() => {
        const actions = document.getElementById('actions')
        const first = actions.firstElementChild.getBoundingClientRect()
        const second = actions.lastElementChild.getBoundingClientRect()
        return { sameRow: Math.abs(first.top - second.top) < 2, width: first.width }
      })
    const collapsed = await measure()
    await page.evaluate(() => document.getElementById('form').setAttribute('data-kxed-expanded', 'true'))
    const expanded = await measure()
    assert.equal(collapsed.sameRow, true)
    assert.equal(expanded.sameRow, true)
    assert.equal(expanded.width, collapsed.width)
  })
})

for (const [width, attrs, columns] of [
  [480, '', 1],
  [700, '', 2],
  [1200, '', 3],
  [480, 'data-columns="2"', 1],
  [700, 'data-columns="2"', 2],
  [1200, 'data-columns="2"', 2],
  [480, 'data-columns="2" data-fit=""', 1],
  [1200, 'data-columns="1"', 1],
]) {
  test(`a ${width}px form with ${attrs || 'no column setting'} lays its fields out in ${columns} column(s), long placeholder included`, async () => {
    await within(form(attrs, ['A', 'B', 'C', 'D', 'E', 'F'], { width: `${width}px`, before: search }), async (page) => {
      const { width: total, cells } = await layout(page)
      const [wide, ...fields] = cells
      assert.equal(new Set(fields.map((cell) => cell.left)).size, columns)
      for (const field of fields) {
        // 多出隐式列时，字段会被挤进几十像素宽的窄列。
        assert.ok(field.width >= total / columns - 24, `field is only ${field.width}px of ${total}px`)
        assert.ok(field.right <= total + 1, `field ends at ${field.right}px of ${total}px`)
      }
      const spanned = Math.min(columns, 2)
      assert.ok(Math.abs(wide.width - (total * spanned) / columns) <= 24, `search is ${wide.width}px of ${total}px`)
    })
  })
}

test('controls in the same column share a left edge whatever their label length, and a composite filter fills its field', async () => {
  const labels = ['Name', 'Telegram 用户 ID 与昵称', '状态', 'Created at', 'A', 'Phone number']
  await within(form('', labels, { width: '700px', after: composite }), async (page) => {
    const { cells, controls } = await layout(page)
    const columns = Map.groupBy(controls.slice(0, labels.length), (_, index) => index % 2)
    for (const column of columns.values()) assert.equal(new Set(column.map((control) => control.left)).size, 1, JSON.stringify(column))
    assert.deepEqual(controls.at(-1), { ...cells.at(-1), top: controls.at(-1).top })
  })
})

test('a composite filter alone in its column is as wide as the long-label fields beside it', async () => {
  await within(form('', ['Telegram 用户 ID 与昵称', 'Telegram 用户 ID 与昵称'], { width: '1000px', after: composite }), async (page) => {
    const { cells } = await layout(page)
    assert.equal(new Set(cells.map((cell) => cell.top)).size, 1)
    for (const cell of cells) assert.ok(Math.abs(cell.width - cells[0].width) <= 4, JSON.stringify(cells))
  })
})

test('the phone sheet stacks each label over a full-width control', async () => {
  const body = form('data-columns="2" data-fit=""', ['Name', 'Status'], { width: '100%', before: search })
  await within(
    body,
    async (page) => {
      const { width, cells, controls } = await layout(page)
      const labels = await page.evaluate(() => [...document.querySelectorAll('.kxed-query-filter-label')].map((el) => Math.round(el.getBoundingClientRect().bottom)))
      assert.ok(width > 300, `fields are ${width}px wide`)
      for (const [index, control] of controls.entries()) {
        assert.equal(control.width, width)
        assert.equal(cells[index].left, 0)
        assert.ok(labels[index] <= control.top, `label ends at ${labels[index]}, control starts at ${control.top}`)
      }
    },
    { width: 390, height: 844 },
  )
})

test('few filters keep fixed-width fields on the left and the action buttons on the right edge', async () => {
  await within(form('data-columns="2" data-fit="" data-kxed-expanded="false"', ['A', 'B']), async (page) => {
    const m = await page.evaluate(() => {
      const main = document.querySelector('.kxed-query-filter-main')
      const pad = parseFloat(getComputedStyle(main).paddingRight)
      const cells = [...document.querySelectorAll('.kxed-query-filter-cell')].map((el) => el.getBoundingClientRect().width)
      const actions = document.getElementById('actions').getBoundingClientRect()
      return { cells, rightGap: main.getBoundingClientRect().right - pad - actions.right, rem: parseFloat(getComputedStyle(document.documentElement).fontSize) }
    })
    for (const width of m.cells) assert.ok(width <= 20 * m.rem + 0.5, `field stretched to ${width}px`)
    assert.ok(Math.abs(m.rightGap) <= 1, `actions sit ${m.rightGap}px away from the right edge`)
  })
})
