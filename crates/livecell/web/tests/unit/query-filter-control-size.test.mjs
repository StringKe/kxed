import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

const ASSETS = fileURLToPath(new URL('../../../assets/', import.meta.url))
const css = (...names) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const cell = (label, control) => `<div class="kxed-query-filter-cell"><span class="kxed-query-filter-label">${label}</span><div class="kxed-query-filter-control">${control}</div></div>`
const body = `<div style="width:70rem"><div class="kxed-query-filter"><div class="kxed-query-filter-main"><div class="kxed-query-filter-fields">
  ${cell('Keyword', '<div class="kxed-input-wrap"><input id="text" class="kxed-input" type="search" placeholder="Search"></div>')}
  ${cell('Joined', '<div class="kxed-date-picker kxed-range-picker kxed-filter-date-range"><div class="kxed-input-wrap"><button id="date" class="kxed-input kxed-date-input" type="button"><span class="kxed-date-input-text kxed-date-range">Start - End</span></button></div></div>')}
</div></div></div></div>`

test('查询区的文本输入与日期区间触发键同宽同高，内部控件不超出外框', async () => {
  const opened = await openPage(browser, body, {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'components.css', 'datetime.css', 'filter-layout.css') } },
    viewport: { width: 1280, height: 800 },
  })
  try {
    const measurements = await opened.page.evaluate(() => {
      const text = document.getElementById('text')
      const date = document.getElementById('date')
      const outer = document.querySelector('.kxed-query-filter').parentElement
      return Array.from({ length: 11 }, (_, i) => {
        outer.style.width = `${520 + 60 * i}px`
        date.firstElementChild.textContent = 'Start - End'.repeat(i + 1)
        return [text, date].map((item) => {
          const wrap = item.parentElement.getBoundingClientRect()
          const rect = item.getBoundingClientRect()
          return [Math.round(wrap.width), wrap.height, rect.height]
        })
      })
    })
    for (const [text, date] of measurements) {
      assert.deepEqual(text, date)
      assert.ok(text[2] > 0 && text[2] <= text[1] - 2, String(text))
    }
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
