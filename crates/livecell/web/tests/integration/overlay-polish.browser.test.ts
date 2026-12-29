import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'
import type { Browser, Page } from 'playwright-core'

// 层 2 收尾：下拉搜索词随收起清掉，高级筛选的「添加条件」与「清空条件」之间留间距。
const css = (...names: string[]) => `<style>[x-cloak]{display:none!important}${names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')}</style>`
const HEAD = css('tokens.css', 'tokens-components.css', 'livecell.css', 'input.css', 'buttons.css', 'collections.css', 'color.css', 'button-variants.css', 'pickers.css', 'select-dropdown.css', 'filter-advanced.css')

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(body: string, run: (page: Page) => Promise<void>) {
  const opened = await openPage(browser, body, { head: HEAD, viewport: { width: 900, height: 600 } })
  try {
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

it('可搜索下拉收起后清掉本地搜索词', async () => {
  const body = `
    <div id="sel" class="kxed-select-panel" x-data="kxedPicker({search:''})" x-on:keydown.escape="escape($event)">
      <button id="open" type="button" class="kxed-select-trigger" x-on:click="show()">Select</button>
      <div class="kxed-select-dropdown" x-show="open" x-cloak>
        <input id="q" type="search" class="kxed-options-search" x-model="search">
        <button type="button" class="kxed-select-option">Alpha</button>
      </div>
    </div>`
  await within(body, async (page) => {
    await page.click('#open')
    await page.waitForFunction(() => document.activeElement?.id === 'q')
    for (const query of ['zz', 'Alpha', '中文']) {
      await page.keyboard.insertText(query)
      expect(await page.inputValue('#q')).toBe(query)
      await page.keyboard.press('Escape')
      await page.waitForFunction(() => window.element('.kxed-select-dropdown').getClientRects().length === 0)
      await page.click('#open')
      await page.waitForFunction(() => document.activeElement?.id === 'q')
      expect(await page.inputValue('#q')).toBe('')
    }
  })
})

it('高级搜索卡片页脚的重置与提交之间留有间距', async () => {
  const body = `
    <div class="kxed-advanced-search-card-footer">
      <button id="reset" type="button" class="kxed-button kxed-button-default">重置</button><button id="submit" type="button" class="kxed-button kxed-color-primary">搜索</button>
    </div>`
  await within(body, async (page) => {
    const gap = await page.evaluate(() => window.element('#submit').getBoundingClientRect().left - window.element('#reset').getBoundingClientRect().right)
    expect(gap >= 4, `间距 ${gap}`).toBeTruthy()
  })
})
