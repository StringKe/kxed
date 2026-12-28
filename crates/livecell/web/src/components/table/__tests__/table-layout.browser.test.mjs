import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const css = (name) => readFileSync(ASSETS + name + '.css', 'utf8')
const STYLE = ['tokens', 'tokens-components', 'input', 'components', 'buttons', 'tables', 'table-view', 'table-column', 'fly-table-ux', 'filter-advanced', 'table-stack'].map(css).join('\n')

let browser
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

const boxes = (page) => page.evaluate(() => Object.fromEntries(['search', 'filter', 'caption', 'head'].map((id) => [id, document.getElementById(id).getBoundingClientRect().toJSON()])))

test('a stacked table keeps one filter row, a full width caption, no empty head strip and paints selection on the card', async () => {
  const { page, close } = await openPage(browser, BODY, { head: `<style>body{margin:0}${STYLE}</style>`, viewport: { width: 390, height: 700 } })
  try {
    const { search, filter, caption, head } = await boxes(page)
    assert.ok(filter.left > search.right && filter.top < search.bottom, `filter shares the search row: ${JSON.stringify({ search, filter })}`)
    assert.equal(Math.round(filter.right), 374)
    assert.equal(Math.round(caption.width), 358)
    assert.equal(head.height, 0)
    const paint = await page.evaluate(() => ['row', 'code'].map((id) => getComputedStyle(document.getElementById(id)).backgroundColor))
    assert.notEqual(paint[0], 'rgba(0, 0, 0, 0)')
    assert.equal(paint[1], 'rgba(0, 0, 0, 0)')
  } finally {
    await close()
  }
})

test('a toggle column label sits on the same line as the neighbouring cell text', async () => {
  const { page, close } = await openPage(browser, BODY, { head: `<style>body{margin:0}${STYLE}</style>`, viewport: { width: 900, height: 500 } })
  try {
    const [code, state] = await page.evaluate(() =>
      ['code', 'state'].map((id) => {
        const range = document.createRange()
        range.selectNodeContents(document.getElementById(id))
        return range.getBoundingClientRect().top
      }),
    )
    assert.ok(Math.abs(code - state) <= 1, `text tops differ: ${code} vs ${state}`)
  } finally {
    await close()
  }
})
