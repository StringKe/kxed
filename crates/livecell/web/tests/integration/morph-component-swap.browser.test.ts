import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { expectReached, launchBrowser, nextFrame, openPage } from '#tests/real-browser'
import { defined } from '#tests/defined'
import type { Browser } from 'playwright-core'

// 复合筛选维度切换时，值控件在 SimpleSelect 与文本框之间互换；morph 不能把旧 Alpine 组件的元素挪给新组件复用。
let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const SELECT = `<div class="kxed-select-panel" x-data="kxedPicker()" x-on:click.outside="close()">
    <input type="hidden" data-kxed-select-input="" value="">
    <div id="trigger" class="kxed-select-trigger" role="combobox" tabindex="0" x-bind:aria-expanded="open" x-on:click="toggle()">All</div>
    <div class="kxed-select-dropdown" x-show="open"><button type="button" class="kxed-select-option" x-on:click="close()">A</button></div>
  </div>`
const TEXT = `<div class="kxed-field" x-data="{}">
    <div class="kxed-field-label">Value</div>
    <div id="wrap" class="kxed-input-wrap"><input id="text" class="kxed-input" type="text"></div>
  </div>`
const row = (value: string) => `<div id="row" class="kxed-filter-composite-control">${value}</div>`

it('值控件在 SimpleSelect 与文本框之间互换时重新挂载 Alpine 组件', async () => {
  const opened = await openPage(browser, row(SELECT))
  const { page } = opened
  const morph = (html: string) => page.evaluate((next) => window.defined(window.Kxed?.patchDomTree)(window.element('#row'), next), html)
  try {
    await morph(row(TEXT))
    await nextFrame(page)
    await expectReached(page, '#wrap', true)
    expect(defined(await page.locator('#text').boundingBox(), '#text 的布局盒').width > 0).toBeTruthy()

    await morph(row(SELECT))
    await nextFrame(page)
    await page.click('#trigger')
    await expectReached(page, '.kxed-select-dropdown', true)
    expect(await page.getAttribute('#trigger', 'aria-expanded')).toBe('true')
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
