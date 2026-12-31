import { readFileSync } from 'node:fs'
import type { Browser, Page } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const css = (name: string) => readFileSync(ASSETS + name + '.css', 'utf8')
const STYLE = ['tokens', 'tokens-components', 'input', 'components', 'buttons', 'tables', 'table-view', 'table-column', 'fly-table-ux', 'filter-advanced', 'table-stack', 'block', 'table'].map(css).join('\n')

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 30_000)

afterAll(async () => {
  await browser?.close()
})

const BODY = `<main class="kxed-fly" style="padding: 0 16px">
  <div class="kxed-table-wrap"><div class="kxed-table-block" id="block">
    <div class="kxed-table-toolbar">
      <h2 class="kxed-table-heading" id="heading">Orders</h2>
      <div class="kxed-table-toolbar-options"><details class="kxed-table-column-toggle"><summary>Columns</summary></details></div>
      <div class="kxed-table-toolbar-filters">
        <div class="kxed-table-toolbar-search">
          <span class="kxed-table-search-wrap" id="search"><input class="kxed-input kxed-table-search"></span>
        </div>
        <div class="kxed-bar-filter-scope"><div class="kxed-bar-filter" id="filter"><button class="kxed-button" style="width: 116px">Filter 2</button></div></div>
        <div class="kxed-filter-chips" id="chips"><span>Paid</span></div>
      </div>
    </div>
    <div class="kxed-table-panel"><div class="kxed-table-scroll">
      <table class="kxed-table" data-stack="narrow">
        <caption id="caption">Caption of a small table</caption>
        <thead class="kxed-table-head"><tr class="kxed-table-row" id="head"><th class="kxed-table-header-cell">Name</th></tr></thead>
        <tbody class="kxed-table-body">
          <tr class="kxed-table-row" id="row" aria-selected="true">
            <td class="kxed-table-cell" id="code" data-label="Code">CH-001</td>
            <td class="kxed-table-cell"><span class="kxed-toggle-cell"><input type="checkbox" role="switch" class="kxed-toggle" checked><span class="kxed-toggle-on" id="state">ON</span></span></td>
          </tr>
          <tr class="kxed-table-row" id="next"><td class="kxed-table-cell" data-label="Code">CH-002</td></tr>
        </tbody>
      </table>
    </div></div>
  </div></div>
</main>`

const boxes = (page: Page) => page.evaluate(() => Object.fromEntries(['block', 'heading', 'search', 'filter', 'chips', 'caption', 'head', 'row', 'next', 'code'].map((id) => [id, window.element(`#${id}`).getBoundingClientRect().toJSON() as DOMRect])))

it('手机上筛选与搜索同一行，每条记录是灰底上的一张白面板，字段左名右值，选中色画在整张卡片上', async () => {
  const { page, close } = await openPage(browser, BODY, { head: `<style>body{margin:0}${STYLE}</style>`, viewport: { width: 390, height: 700 } })
  try {
    const { block, heading, search, filter, chips, caption, head, row, next, code } = await boxes(page)
    const dump = JSON.stringify({ block, heading, search, filter, chips, row, next, code })
    expect(filter.left > search.right && filter.top < search.bottom, `筛选与搜索同一行：${dump}`).toBeTruthy()
    expect(heading.bottom <= search.top && search.bottom <= chips.top, `标题在搜索上方，已生效标签在搜索下方：${dump}`).toBeTruthy()
    expect(Math.round(filter.right), dump).toBe(374 - 12 - 4)
    expect(Math.round(caption.width)).toBe(358 - 4 * 2)
    expect(head.height).toBe(0)
    expect([row.left - block.left, block.right - row.right, next.top - row.bottom].map(Math.round), `记录四周露出 4px 灰底：${dump}`).toStrictEqual([4, 4, 4])
    const paint = await page.evaluate(() => ['row', 'code', 'next'].map((id) => getComputedStyle(window.element(`#${id}`)).backgroundColor))
    expect(paint[0]).not.toBe('rgba(0, 0, 0, 0)')
    expect(paint[1]).toBe('rgba(0, 0, 0, 0)')
    // 行底色由相对颜色算出，浏览器可能写成 color() 形式。
    expect(paint[2]).toMatch(/^(rgb\(255, 255, 255\)|color\(srgb 1 1 1\))$/)
    const value = await page.evaluate(() => {
      const cell = window.element('#code')
      const range = document.createRange()
      range.selectNodeContents(cell)
      return cell.getBoundingClientRect().right - range.getBoundingClientRect().right
    })
    expect(Math.abs(value) <= 1, `取值离行尾 ${value}px`).toBeTruthy()
  } finally {
    await close()
  }
})

it('外壳外的堆叠表格不画灰底与白面板，字段两列并排、列名在取值上方', async () => {
  const { page, close } = await openPage(browser, BODY.replace('class="kxed-fly"', ''), { head: `<style>body{margin:0}${STYLE}</style>`, viewport: { width: 390, height: 700 } })
  try {
    const got = await page.evaluate(() => {
      const style = (id: string) => getComputedStyle(window.element(`#${id}`))
      return {
        block: [style('block').backgroundColor, style('block').padding],
        row: [style('row').gridTemplateColumns.split(' ').length, style('row').borderTopWidth, style('row').borderTopLeftRadius],
        code: [style('code').textAlign, getComputedStyle(window.element('#code'), '::before').float],
      }
    })
    expect(got).toStrictEqual({ block: ['rgba(0, 0, 0, 0)', '0px'], row: [2, '0px', '0px'], code: ['start', 'none'] })
  } finally {
    await close()
  }
})

it('开关列的状态文字与相邻单元格文字同一行', async () => {
  const { page, close } = await openPage(browser, BODY, { head: `<style>body{margin:0}${STYLE}</style>`, viewport: { width: 900, height: 500 } })
  try {
    const [code, state] = await page.evaluate(() =>
      ['code', 'state'].map((id) => {
        const range = document.createRange()
        range.selectNodeContents(window.element(`#${id}`))
        return range.getBoundingClientRect().top
      }),
    )
    expect(Math.abs(code - state) <= 1, `两处文字顶部不齐：${code} 与 ${state}`).toBeTruthy()
  } finally {
    await close()
  }
})

it('报表页部件之上的筛选行是一块灰底，七个筛选加重置在 1440 宽放下一行，日期框带日历图标', async () => {
  const select = '<div class="kxed-field"><button class="kxed-button" style="width:100%">按渠道</button></div>'
  const date = '<div class="kxed-field"><button class="kxed-date-input" style="width:100%"><span class="kxed-date-input-placeholder">自选日期</span></button></div>'
  const bar = `<main class="kxed-fly" style="width:1136px"><div class="kxed-table-wrap"><div class="kxed-table-toolbar" id="toolbar"><div class="kxed-table-toolbar-filters"><div class="kxed-bar-filter-scope"><div class="kxed-bar-filter"><div class="kxed-bar-filter-fields">${date}${select.repeat(6)}</div><div class="kxed-bar-filter-actions"><button class="kxed-button" id="reset">重置</button></div></div></div></div></div></div></main>`
  const { page, close } = await openPage(browser, bar, { head: `<style>body{margin:0}${STYLE}${css('datetime')}</style>`, viewport: { width: 1440, height: 700 } })
  try {
    const layout = await page.evaluate(() => {
      const toolbar = window.element('#toolbar')
      const fields = [...toolbar.querySelectorAll('.kxed-field, #reset')].map((node) => node.getBoundingClientRect())
      return {
        rows: new Set(fields.map((rect) => Math.round(rect.top + rect.height / 2))).size,
        widths: new Set(fields.slice(0, 7).map((rect) => Math.round(rect.width))).size,
        padding: getComputedStyle(toolbar).paddingTop,
        filled: getComputedStyle(toolbar).backgroundColor !== 'rgba(0, 0, 0, 0)',
        icon: getComputedStyle(window.element('.kxed-date-input'), '::after').width,
      }
    })
    expect(layout).toStrictEqual({ rows: 1, widths: 1, padding: '8px', filled: true, icon: '16px' })
  } finally {
    await close()
  }
})
