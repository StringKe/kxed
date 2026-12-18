import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { bundle, launchBrowser, openPage } from './support/real-browser.mjs'

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

// 与 SDUI Tabs 非持久化形态同构：Alpine 的 active 决定面板 x-show。
const body = `
  <div class="kxed-tabs" x-data="{active:0}">
    <div class="kxed-tab-list" role="tablist" data-livecell-tabs>
      <button id="t-0" class="kxed-tab" type="button" role="tab" aria-controls="p-0" x-bind:aria-selected="active === 0" x-on:click="active = 0">Basic</button>
      <button id="t-1" class="kxed-tab" type="button" role="tab" aria-controls="p-1" x-bind:aria-selected="active === 1" x-on:click="active = 1">Limits</button>
    </div>
    <div id="p-0" role="tabpanel" aria-labelledby="t-0" x-show="active === 0">
      <div data-livecell-field><input id="name" type="text" value="ok"></div>
    </div>
    <div id="p-1" role="tabpanel" aria-labelledby="t-1" x-cloak x-show="active === 1">
      <div data-livecell-field><input id="quota" type="text" aria-invalid="true"><input type="hidden" aria-invalid="true"></div>
      <div data-livecell-field><input id="burst" type="text"></div>
    </div>
  </div>`

test('each tab counts the invalid fields in its panel and follows later aria-invalid changes', async () => {
  const opened = await openPage(browser, body)
  const { page } = opened
  try {
    assert.equal(await page.getAttribute('#t-1', 'data-kxed-errors'), '1')
    assert.equal(await page.getAttribute('#t-0', 'data-kxed-errors'), null)
    await page.evaluate(() => document.getElementById('burst').setAttribute('aria-invalid', 'true'))
    await page.waitForFunction(() => document.getElementById('t-1').getAttribute('data-kxed-errors') === '2')
    await page.evaluate(() => {
      for (const element of document.querySelectorAll('#p-1 [aria-invalid]')) element.removeAttribute('aria-invalid')
    })
    await page.waitForFunction(() => !document.getElementById('t-1').hasAttribute('data-kxed-errors'))
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})

test('a server validation error inside an unselected tab opens that tab before focusing the field', async () => {
  const entry = await bundle('browser/tests/support/local-first-entry.mjs')
  const opened = await openPage(browser, body, { runtime: false, application: '<script defer src="/local.js"></script>', files: { '/local.js': { type: 'text/javascript', body: entry } } })
  const { page } = opened
  try {
    await page.waitForFunction(() => window.kxedLocal !== undefined)
    await page.evaluate(() => window.dispatchEvent(new CustomEvent('livecell:validation')))
    await page.waitForFunction(() => document.activeElement?.id === 'quota', undefined, { timeout: 3000 })
    assert.equal(await page.getAttribute('#t-1', 'aria-selected'), 'true')
    assert.equal(await page.isVisible('#quota'), true)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
