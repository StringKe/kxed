import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

const ASSETS = fileURLToPath(new URL('../../assets/', import.meta.url))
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
    const { page } = opened
    const box = (selector) => page.locator(selector).evaluate((el) => el.getBoundingClientRect().toJSON())
    const [text, date] = [await box('#text'), await box('#date')]
    const [textWrap, dateWrap] = [await box('#text >> xpath=..'), await box('#date >> xpath=..')]
    assert.equal(Math.round(textWrap.width), Math.round(dateWrap.width))
    assert.equal(textWrap.height, dateWrap.height)
    assert.equal(text.height, date.height, `文本输入 ${text.height}，日期触发键 ${date.height}`)
    assert.ok(text.height <= textWrap.height - 2, `输入 ${text.height} 超出外框内沿 ${textWrap.height - 2}`)
  } finally {
    await opened.close()
  }
})
