import { readFileSync } from 'node:fs'
import type { Browser, Page, ViewportSize } from 'playwright-core'
import { defined } from '#tests/defined'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const css = (...names: string[]) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const cell = (label: string, modifier = '') => `
  <div class="kxed-query-filter-cell ${modifier}">
    ${label && `<span class="kxed-query-filter-label">${label}</span>`}
    <div class="kxed-query-filter-control"><div class="kxed-input-wrap"><input class="kxed-input"></div></div>
  </div>`

// 占位文字超过一格放得下的长度时，服务端给搜索格加 -wide；复合筛选不出外层标签。
const search = cell('Search', 'kxed-query-filter-cell-search kxed-query-filter-cell-wide').replace('<input ', '<input placeholder="Search by name, phone number or email address" ')
const composite = cell('', 'kxed-query-filter-cell-composite')

const form = (attrs: string, labels: string[], { width = '70rem', before = '', after = '' } = {}) => `
  <div style="width: ${width}">
    <div id="form" class="kxed-query-filter" ${attrs}>
      <div class="kxed-query-filter-main">
        <div class="kxed-query-filter-fields">${before}${labels.map((label) => cell(label)).join('')}${after}</div>
        <div id="actions" class="kxed-query-filter-actions"><button class="kxed-button">Query</button><button class="kxed-button">Reset</button></div>
      </div>
      <div class="kxed-query-filter-toggle-wrap"><button id="toggle" class="kxed-query-filter-toggle">Expand</button></div>
    </div>
  </div>`

const layout = (page: Page) =>
  page.evaluate(() => {
    const fields = window.element('.kxed-query-filter-fields').getBoundingClientRect()
    const box = (el: Element) => {
      const rect = el.getBoundingClientRect()
      return { left: Math.round(rect.left - fields.left), right: Math.round(rect.right - fields.left), top: Math.round(rect.top), width: Math.round(rect.width) }
    }
    const cells = [...document.querySelectorAll('.kxed-query-filter-cell')]
    return { width: Math.round(fields.width), cells: cells.map(box), controls: cells.map((el) => box(window.element('.kxed-query-filter-control', el))) }
  })

async function within(body: string, run: (page: Page) => Promise<void>, viewport: ViewportSize = { width: 1280, height: 800 }) {
  const opened = await openPage(browser, body, {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'input.css', 'components.css', 'filter-layout.css') } },
    viewport,
  })
  try {
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

it('过长的筛选标签换行显示，不被截断', async () => {
  await within(form('data-kxed-expanded="false"', ['Telegram 用户 ID', 'Name', 'Status']), async (page) => {
    const clipped = await page.evaluate(() => [...document.querySelectorAll('.kxed-query-filter-label')].filter((el) => el.scrollWidth > el.clientWidth).length)
    expect(clipped).toBe(0)
  })
})

it('表单展开时操作按钮保持同一行、尺寸不变', async () => {
  await within(form('data-kxed-expanded="false"', ['A', 'B', 'C']), async (page) => {
    const measure = () =>
      page.evaluate(() => {
        const actions = window.element('#actions')
        const first = window.defined(actions.firstElementChild).getBoundingClientRect()
        const second = window.defined(actions.lastElementChild).getBoundingClientRect()
        return { sameRow: Math.abs(first.top - second.top) < 2, width: first.width }
      })
    const collapsed = await measure()
    await page.evaluate(() => window.element('#form').setAttribute('data-kxed-expanded', 'true'))
    const expanded = await measure()
    expect(collapsed.sameRow).toBe(true)
    expect(expanded.sameRow).toBe(true)
    expect(expanded.width).toBe(collapsed.width)
  })
})

const COLUMNS: [number, string, number][] = [
  [480, '', 1],
  [700, '', 2],
  [1200, '', 3],
  [480, 'data-columns="2"', 1],
  [700, 'data-columns="2"', 2],
  [1200, 'data-columns="2"', 2],
  [480, 'data-columns="2" data-fit=""', 1],
  [1200, 'data-columns="1"', 1],
]
for (const [width, attrs, columns] of COLUMNS) {
  it(`${width}px 的表单在 ${attrs || '未设列数'} 时字段排成 ${columns} 列，带长占位文字的字段也一样`, async () => {
    await within(form(attrs, ['A', 'B', 'C', 'D', 'E', 'F'], { width: `${width}px`, before: search }), async (page) => {
      const { width: total, cells } = await layout(page)
      const [wide, ...fields] = cells
      expect(new Set(fields.map((cell) => cell.left)).size).toBe(columns)
      for (const field of fields) {
        // 多出隐式列时，字段会被挤进几十像素宽的窄列。
        expect(field.width >= total / columns - 24, `字段宽度只有 ${field.width}px，总宽 ${total}px`).toBeTruthy()
        expect(field.right <= total + 1, `字段右缘在 ${field.right}px，总宽 ${total}px`).toBeTruthy()
      }
      const spanned = Math.min(columns, 2)
      expect(Math.abs(wide.width - (total * spanned) / columns) <= 24, `搜索格宽度 ${wide.width}px，总宽 ${total}px`).toBeTruthy()
    })
  })
}

it('同一列的控件不论标签长短左缘对齐，复合筛选占满所在字段', async () => {
  const labels = ['Name', 'Telegram 用户 ID 与昵称', '状态', 'Created at', 'A', 'Phone number']
  await within(form('', labels, { width: '700px', after: composite }), async (page) => {
    const { cells, controls } = await layout(page)
    const columns = Map.groupBy(controls.slice(0, labels.length), (_, index) => index % 2)
    for (const column of columns.values()) expect(new Set(column.map((control) => control.left)).size, JSON.stringify(column)).toBe(1)
    expect(controls.at(-1)).toStrictEqual({ ...cells.at(-1), top: defined(controls.at(-1), '复合筛选控件').top })
  })
})

it('复合筛选独占一列时与旁边长标签字段同宽', async () => {
  await within(form('', ['Telegram 用户 ID 与昵称', 'Telegram 用户 ID 与昵称'], { width: '1000px', after: composite }), async (page) => {
    const { cells } = await layout(page)
    expect(new Set(cells.map((cell) => cell.top)).size).toBe(1)
    for (const cell of cells) expect(Math.abs(cell.width - cells[0].width) <= 4, JSON.stringify(cells)).toBeTruthy()
  })
})

it('手机宽度下每个标签叠在占满整宽的控件上方', async () => {
  const body = form('data-columns="2" data-fit=""', ['Name', 'Status'], { width: '100%', before: search })
  await within(
    body,
    async (page) => {
      const { width, cells, controls } = await layout(page)
      const labels = await page.evaluate(() => [...document.querySelectorAll('.kxed-query-filter-label')].map((el) => Math.round(el.getBoundingClientRect().bottom)))
      expect(width > 300, `字段区宽 ${width}px`).toBeTruthy()
      for (const [index, control] of controls.entries()) {
        expect(control.width).toBe(width)
        expect(cells[index].left).toBe(0)
        expect(labels[index] <= control.top, `标签下缘在 ${labels[index]}，控件上缘在 ${control.top}`).toBeTruthy()
      }
    },
    { width: 390, height: 844 },
  )
})

it('筛选项少时字段保持定宽靠左，操作按钮贴右缘', async () => {
  await within(form('data-columns="2" data-fit="" data-kxed-expanded="false"', ['A', 'B']), async (page) => {
    const m = await page.evaluate(() => {
      const main = window.element('.kxed-query-filter-main')
      const pad = parseFloat(getComputedStyle(main).paddingRight)
      const cells = [...document.querySelectorAll('.kxed-query-filter-cell')].map((el) => el.getBoundingClientRect().width)
      const actions = window.element('#actions').getBoundingClientRect()
      return { cells, rightGap: main.getBoundingClientRect().right - pad - actions.right, rem: parseFloat(getComputedStyle(document.documentElement).fontSize) }
    })
    for (const width of m.cells) expect(width <= 20 * m.rem + 0.5, `字段被拉宽到 ${width}px`).toBeTruthy()
    expect(Math.abs(m.rightGap) <= 1, `操作按钮距右缘 ${m.rightGap}px`).toBeTruthy()
  })
})
