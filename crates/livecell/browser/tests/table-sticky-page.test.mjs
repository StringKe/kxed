import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

const css = (name) => readFileSync(new URL(`../../assets/${name}.css`, import.meta.url), 'utf8')
const sheets = ['tokens', 'motion', 'livecell', 'components', 'surface', 'buttons', 'tables', 'table-view']
let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

test('sticky_header 的表头随页面滚动停在偏移处', async () => {
  const rows = Array.from({ length: 60 }, (_, i) => `<tr class="kxed-table-row"><td class="kxed-table-cell">row ${i}</td></tr>`).join('')
  const body = `<div class="kxed-table-scroll"><table class="kxed-table" data-sticky-page style="--kxed-table-sticky-top:56px"><thead class="kxed-table-head"><tr class="kxed-table-row"><th class="kxed-table-header-cell" id="h">Name</th></tr></thead><tbody class="kxed-table-body">${rows}</tbody></table></div>`
  const opened = await openPage(browser, body, { head: `<style>${sheets.map(css).join('\n')}</style>`, viewport: { width: 900, height: 600 } })
  try {
    await opened.page.evaluate(() => window.scrollTo(0, 800))
    const top = await opened.page.locator('#h').evaluate((el) => el.getBoundingClientRect().top)
    assert.equal(Math.round(top), 56)
  } finally {
    await opened.close()
  }
})
