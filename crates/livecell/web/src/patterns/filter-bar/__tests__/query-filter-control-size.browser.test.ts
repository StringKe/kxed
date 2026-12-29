import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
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

const cell = (label: string, control: string) => `<div class="kxed-query-filter-cell"><span class="kxed-query-filter-label">${label}</span><div class="kxed-query-filter-control">${control}</div></div>`
const body = `<div style="width:70rem"><div class="kxed-query-filter"><div class="kxed-query-filter-main"><div class="kxed-query-filter-fields">
  ${cell('Keyword', '<div class="kxed-input-wrap"><input id="text" class="kxed-input" type="search" placeholder="Search"></div>')}
  ${cell('Joined', '<div class="kxed-date-picker kxed-range-picker kxed-filter-date-range"><div class="kxed-input-wrap"><button id="date" class="kxed-input kxed-date-input" type="button"><span class="kxed-date-input-text kxed-date-range">Start - End</span></button></div></div>')}
</div></div></div></div>`

it('查询区的文本输入与日期区间触发键同宽同高，内部控件不超出外框', async () => {
  const opened = await openPage(browser, body, {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'input.css', 'components.css', 'datetime.css', 'filter-layout.css') } },
    viewport: { width: 1280, height: 800 },
  })
  try {
    const measurements = await opened.page.evaluate(() => {
      const text = window.element('#text')
      const date = window.element('#date')
      const outer = window.defined(window.element('.kxed-query-filter').parentElement)
      return Array.from({ length: 11 }, (_, i) => {
        outer.style.width = `${520 + 60 * i}px`
        window.defined(date.firstElementChild).textContent = 'Start - End'.repeat(i + 1)
        return [text, date].map((item) => {
          const wrap = window.defined(item.parentElement).getBoundingClientRect()
          const rect = item.getBoundingClientRect()
          return [Math.round(wrap.width), wrap.height, rect.height]
        })
      })
    })
    for (const [text, date] of measurements) {
      expect(text).toStrictEqual(date)
      expect(text[2] > 0 && text[2] <= text[1] - 2, String(text)).toBeTruthy()
    }
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
