import { readFileSync } from 'node:fs'
import type { Browser, Page } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const css = (name: string) => readFileSync(ASSETS + name + '.css', 'utf8')
const STYLE = ['tokens', 'tokens-components', 'input', 'components', 'buttons', 'tables', 'table-view', 'table-column', 'fly-table-ux', 'filter-advanced', 'table-stack'].map(css).join('\n')

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 30_000)

afterAll(async () => {
  await browser?.close()
})

const BODY = `<main style="padding: 0 16px">
  <div class="kxed-table-wrap">
    <div class="kxed-table-toolbar">
      <div class="kxed-table-toolbar-search">
        <span class="kxed-table-search-wrap" id="search"><input class="kxed-input kxed-table-search"></span>
        <div class="kxed-bar-filter-scope"><div class="kxed-bar-filter" id="filter"><button class="kxed-button" style="width: 116px">Filter 2</button></div></div>
      </div>
      <div class="kxed-table-toolbar-options"><span><span class="kxed-table-column-toggle">Columns</span></span></div>
    </div>
    <div class="kxed-table-scroll">
      <table class="kxed-table" data-stack="narrow">
        <caption id="caption">Caption of a small table</caption>
        <thead class="kxed-table-head"><tr class="kxed-table-row" id="head"><th class="kxed-table-header-cell">Name</th></tr></thead>
        <tbody class="kxed-table-body">
          <tr class="kxed-table-row" id="row" aria-selected="true">
            <td class="kxed-table-cell" id="code" data-label="Code">CH-001</td>
            <td class="kxed-table-cell"><span class="kxed-toggle-cell"><input type="checkbox" role="switch" class="kxed-toggle" checked><span class="kxed-toggle-on" id="state">ON</span></span></td>
          </tr>
        </tbody>
      </table>
    </div>
  </div>
</main>`

const boxes = (page: Page) => page.evaluate(() => Object.fromEntries(['search', 'filter', 'caption', 'head'].map((id) => [id, window.element(`#${id}`).getBoundingClientRect().toJSON() as DOMRect])))

it('堆叠表格的筛选与搜索同一行、标题占满宽度、没有空的表头条，选中色画在整张卡片上', async () => {
  const { page, close } = await openPage(browser, BODY, { head: `<style>body{margin:0}${STYLE}</style>`, viewport: { width: 390, height: 700 } })
  try {
    const { search, filter, caption, head } = await boxes(page)
    expect(filter.left > search.right && filter.top < search.bottom, `筛选与搜索同一行：${JSON.stringify({ search, filter })}`).toBeTruthy()
    expect(Math.round(filter.right)).toBe(374)
    expect(Math.round(caption.width)).toBe(358)
    expect(head.height).toBe(0)
    const paint = await page.evaluate(() => ['row', 'code'].map((id) => getComputedStyle(window.element(`#${id}`)).backgroundColor))
    expect(paint[0]).not.toBe('rgba(0, 0, 0, 0)')
    expect(paint[1]).toBe('rgba(0, 0, 0, 0)')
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
