import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

// 层 2 收尾：下拉搜索词随收起清掉，高级筛选的「添加条件」与「清空条件」之间留间距。
const ASSETS = fileURLToPath(new URL('../../assets/', import.meta.url))
const css = (...names) => `<style>[x-cloak]{display:none!important}${names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')}</style>`
const HEAD = css('tokens.css', 'livecell.css', 'buttons.css', 'color.css', 'pickers.css', 'select-dropdown.css', 'filter-advanced.css')

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(body, run) {
  const opened = await openPage(browser, body, { head: HEAD, viewport: { width: 900, height: 600 } })
  try {
    await run(opened.page)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
}

test('searchable select forgets its local search text once the dropdown closes', async () => {
  const body = `
    <div id="sel" class="kxed-select-panel" x-data="kxedPicker({search:''})" x-on:keydown.escape="escape($event)">
      <button id="open" type="button" class="kxed-select-trigger" x-on:click="open = true">Select</button>
      <div class="kxed-select-dropdown" x-show="open" x-cloak>
        <input id="q" type="search" class="kxed-options-search" x-model="search">
        <button type="button" class="kxed-select-option">Alpha</button>
      </div>
    </div>`
  await within(body, async (page) => {
    await page.click('#open')
    await page.waitForFunction(() => document.activeElement?.id === 'q')
    await page.keyboard.type('zz')
    assert.equal(await page.inputValue('#q'), 'zz')
    await page.keyboard.press('Escape')
    await page.waitForFunction(() => document.querySelector('.kxed-select-dropdown').getClientRects().length === 0)
    await page.click('#open')
    await page.waitForFunction(() => document.activeElement?.id === 'q')
    assert.equal(await page.inputValue('#q'), '')
  })
})

test('filter builder tools keep a gap between add and clear', async () => {
  const body = `
    <div class="kxed-filter-builder-footer"><div class="kxed-filter-builder-tools">
      <button id="add" type="button" class="kxed-button kxed-button-default">添加条件</button><button id="clear" type="button" class="kxed-button kxed-button-subtle">清空条件</button>
    </div></div>`
  await within(body, async (page) => {
    const gap = await page.evaluate(() => document.getElementById('clear').getBoundingClientRect().left - document.getElementById('add').getBoundingClientRect().right)
    assert.ok(gap >= 4, `gap ${gap}`)
  })
})
