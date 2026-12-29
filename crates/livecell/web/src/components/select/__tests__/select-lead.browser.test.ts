import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
import { defined } from '#tests/defined'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

// 选项前缀（色点或图标）：浏览器端同步选中态时，触发键要跟着换成所选项的前缀。
const css = (...names: string[]) => `<style>[x-cloak]{display:none!important}${names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')}</style>`
const HEAD = css('tokens.css', 'tokens-components.css', 'livecell.css', 'input.css', 'collections.css', 'color.css', 'pickers.css', 'select-dropdown.css')

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

it('单选触发键换成新选项的前缀', async () => {
  const body = `
    <div id="lc-page" data-livecell-page="page-1" data-livecell-detached>
      <button id="set-blue" type="button" x-data x-on:click="$set('tone', 'blue')">Blue</button>
      <button id="set-plain" type="button" x-data x-on:click="$set('tone', 'plain')">Plain</button>
      <div class="kxed-select-panel kxed-picker-root" x-data="kxedPicker()">
        <input type="hidden" data-livecell-bind="field:tone" value="red" />
        <div class="kxed-input kxed-select-trigger" role="combobox" tabindex="0">
          <span id="label" data-livecell-selected-label="tone"><span class="kxed-select-lead kxed-color-red" data-kxed-select-lead="dot"></span>Red</span>
        </div>
        <div class="kxed-select-dropdown" x-show="open" x-cloak>
          <button type="button" class="kxed-select-option" role="option" data-kxed-value="red" data-livecell-label="Red" aria-selected="true"><span class="kxed-select-option-main"><span class="kxed-select-lead kxed-color-red" data-kxed-select-lead="dot"></span>Red</span></button>
          <button type="button" class="kxed-select-option" role="option" data-kxed-value="blue" data-livecell-label="Blue" aria-selected="false"><span class="kxed-select-option-main"><span class="kxed-select-lead kxed-color-blue" data-kxed-select-lead="dot"></span>Blue</span></button>
          <button type="button" class="kxed-select-option" role="option" data-kxed-value="plain" data-livecell-label="Plain" aria-selected="false">Plain</button>
        </div>
      </div>
    </div>`
  const opened = await openPage(browser, body, { head: HEAD })
  try {
    const { page } = opened
    await page.click('#set-blue')
    expect(await page.textContent('#label')).toBe('Blue')
    expect(await page.locator('#label .kxed-select-lead.kxed-color-blue').count()).toBe(1)
    expect(await page.locator('#label .kxed-select-lead').count()).toBe(1)
    const dot = defined(await page.locator('#label .kxed-select-lead').boundingBox(), '色点的布局盒')
    expect(dot.width > 0 && dot.width === dot.height, '色点应画成正方形').toBeTruthy()

    await page.click('#set-plain')
    expect(await page.textContent('#label')).toBe('Plain')
    expect(await page.locator('#label .kxed-select-lead').count()).toBe(0)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
