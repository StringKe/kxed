import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

const css = (name) => readFileSync(new URL(`../../../assets/${name}.css`, import.meta.url), 'utf8')
const sheets = ['tokens', 'tokens-components', 'motion', 'livecell', 'components', 'surface', 'buttons', 'tables', 'table-column', 'table-view', 'fly-table-ux']
let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const rect = (page, selector) => page.locator(selector).evaluate((el) => el.getBoundingClientRect().toJSON())

test('空结果时选择列与声明了宽度的列，位置和宽度与有数据时一致', async () => {
  const table = (rows) => `<div class="kxed-table-scroll"><table class="kxed-table" data-density="middle"><thead class="kxed-table-head"><tr class="kxed-table-row">
    <th class="kxed-table-header-cell" id="sel"><button class="kxed-table-select-all" type="button" role="checkbox" aria-checked="false"></button></th>
    <th class="kxed-table-header-cell" id="title" style="width:22rem">Title</th>
    <th class="kxed-table-header-cell">Status</th>
  </tr></thead><tbody class="kxed-table-body">${rows}</tbody></table></div>`
  const data = '<tr class="kxed-table-row"><td class="kxed-table-cell"><input type="checkbox"></td><td class="kxed-table-cell">A note title</td><td class="kxed-table-cell">open</td></tr>'
  const empty = '<tr class="kxed-table-row" data-state="empty"><td class="kxed-table-empty" colspan="3">No data</td></tr>'
  const measure = async (rows) => {
    const opened = await openPage(browser, table(rows), { head: `<style>${sheets.map(css).join('\n')}</style>`, viewport: { width: 1280, height: 600 } })
    try {
      return { sel: await rect(opened.page, '#sel'), title: await rect(opened.page, '#title') }
    } finally {
      await opened.close()
    }
  }
  const [withData, withoutData] = [await measure(data), await measure(empty)]
  for (const key of ['sel', 'title']) {
    for (const edge of ['left', 'width']) {
      const diff = Math.abs(withData[key][edge] - withoutData[key][edge])
      assert.ok(diff <= 1, `${key}.${edge} 有数据 ${withData[key][edge]}，空结果 ${withoutData[key][edge]}`)
    }
  }
})

// 表头的可见内容右缘（文字或排序键）要与数字单元格的内容右缘对齐，差值不得超过 1px。
test.each(['text-align:end', 'text-align : end', 'text-align:  end', 'TEXT-ALIGN:end', 'text-align:\tend', 'text-align :end;'])('右对齐数值列的表头文字右缘与单元格数字右缘对齐，排序箭头不占右侧位置（%s）', async (alignment) => {
  const body = `<div class="kxed-table-scroll"><table class="kxed-table"><thead class="kxed-table-head"><tr class="kxed-table-row">
    <th class="kxed-table-header-cell">Name</th>
    <th class="kxed-table-header-cell" id="sorted" data-align="end" style="${alignment}" aria-sort="none"><span class="kxed-col-resize-handle" role="separator"></span><a class="kxed-table-sort" id="sort" href="#s"><span id="label">Quota</span></a></th>
    <th class="kxed-table-header-cell" id="plain" data-align="end" style="${alignment}"><span id="plain-label">Count</span></th>
  </tr></thead><tbody class="kxed-table-body"><tr class="kxed-table-row">
    <td class="kxed-table-cell">a</td>
    <td class="kxed-table-cell kxed-table-number" id="n1" style="${alignment}"><span id="v1">12,345</span></td>
    <td class="kxed-table-cell kxed-table-number" id="n2" style="${alignment}"><span id="v2">7</span></td>
  </tr></tbody></table></div>`
  const opened = await openPage(browser, body, { head: `<style>${sheets.map(css).join('\n')}</style>`, viewport: { width: 900, height: 600 } })
  try {
    const { page } = opened
    const boxes = await page.evaluate(() => {
      const table = document.querySelector('table')
      const right = (id) => document.getElementById(id).getBoundingClientRect().right
      return Array.from({ length: 12 }, (_, n) => {
        table.style.width = `${420 + 33 * n}px`
        document.getElementById('sorted').setAttribute('aria-sort', ['none', 'ascending', 'descending'][n % 3])
        document.getElementById('v1').textContent = (10 ** n + 12345).toLocaleString('en-US')
        document.getElementById('v2').textContent = String(10 ** (11 - n))
        return [right('label') - right('v1'), right('sort') - right('v1'), right('plain-label') - right('v2')]
      })
    })
    for (const [sorted, hit, plain] of boxes) {
      assert.ok(Math.abs(sorted) <= 1 && hit >= -1 && Math.abs(plain) <= 1, JSON.stringify({ sorted, hit, plain }))
    }
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
