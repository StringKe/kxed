import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, nextFrame, openPage, reaches } from './support/real-browser.mjs'

// hub-M136：高级筛选切字段时，值控件在 SimpleSelect 与文本框之间互换；morph 不能把旧 Alpine 组件的元素挪给新组件复用。
let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const SELECT = `<div class="kxed-select-panel" x-data="kxedPicker()" x-on:click.outside="open = false">
    <input type="hidden" data-kxed-select-input="" value="">
    <div id="trigger" class="kxed-select-trigger" role="combobox" tabindex="0" x-bind:aria-expanded="open" x-on:click="open = !open">All</div>
    <div class="kxed-select-dropdown" x-show="open"><button type="button" class="kxed-select-option" x-on:click="open = false">A</button></div>
  </div>`
const TEXT = `<div class="kxed-field" x-data="{}">
    <div class="kxed-field-label">Value</div>
    <div id="wrap" class="kxed-input-wrap"><input id="text" class="kxed-input" type="text"></div>
  </div>`
const row = (value) => `<div id="row" class="kxed-filter-builder-row">${value}</div>`

test('swapping the value control between SimpleSelect and text input remounts the Alpine component', async () => {
  const opened = await openPage(browser, row(SELECT))
  const { page } = opened
  const morph = (html) => page.evaluate((next) => window.Kxed.patchDomTree(document.getElementById('row'), next), html)
  try {
    await morph(row(TEXT))
    await nextFrame(page)
    await reaches(page, '#wrap', true)
    assert.ok((await page.locator('#text').boundingBox()).width > 0)

    await morph(row(SELECT))
    await nextFrame(page)
    await page.click('#trigger')
    await reaches(page, '.kxed-select-dropdown', true)
    assert.equal(await page.getAttribute('#trigger', 'aria-expanded'), 'true')
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
