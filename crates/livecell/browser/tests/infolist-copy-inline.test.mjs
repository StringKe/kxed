import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

const css = (name) => readFileSync(new URL(`../../assets/${name}.css`, import.meta.url), 'utf8')
const sheets = ['tokens', 'tokens-components', 'motion', 'livecell', 'components', 'surface', 'buttons', 'infolist']
let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const rect = (page, selector) => page.locator(selector).evaluate((el) => el.getBoundingClientRect().toJSON())

test('长值条目的复制键紧跟在值后面，与值首行同排，不另起一行', async () => {
  const copy = '<span class="kxed-action-tooltip"><button type="button" class="kxed-button kxed-action-icon kxed-button-subtle" data-kxed-copy-button aria-label="Copy">c</button></span>'
  const long = 'sig=' + 'abcdef0123456789'.repeat(12)
  const body = `<dl class="kxed-infolist" style="width:420px"><div class="kxed-infolist-entry" id="e"><dt class="kxed-infolist-entry-label">Sig</dt><dd class="kxed-infolist-entry-value"><span id="v">${long}</span>${copy}</dd></div></dl>`
  const opened = await openPage(browser, body, { head: `<style>${sheets.map(css).join('\n')}</style>`, viewport: { width: 600, height: 600 } })
  try {
    const value = await rect(opened.page, '#v')
    const button = await rect(opened.page, '[data-kxed-copy-button]')
    assert.ok(button.top < value.top + 40, `复制键 top ${button.top} 落到了值首行之外（值 top ${value.top}）`)
    assert.ok(button.left >= value.right - 1, `复制键应在值右侧：键 left ${button.left}，值 right ${value.right}`)
  } finally {
    await opened.close()
  }
})
