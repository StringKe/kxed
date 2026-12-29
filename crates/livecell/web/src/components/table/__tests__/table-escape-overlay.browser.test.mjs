import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

// 收起的弹窗也在页面里：动作弹窗只剩外层，帮助弹窗连同 aria-modal 面板一起留着。弹窗关掉了「按 Escape 收起」，按键才会轮到表格来判断。
test.each([
  ['an action modal', "kxedDisclosure({trigger: 'open'})", ''],
  ['a help modal', "kxedDisclosure({trigger: 'open', panel: 'panel'})", '<div role="dialog" aria-modal="true" tabindex="-1" x-ref="panel">help</div>'],
])('Escape clears the focused cell and row while %s is closed and leaves them alone while it is open', async (_name, scope, panel) => {
  const body = `
    <table class="kxed-table"><tbody class="kxed-table-body"><tr id="row" class="kxed-table-row" data-row-key="1"><td id="cell" class="kxed-table-cell">ORDER-1</td></tr></tbody></table>
    <div x-data="${scope}">
      <button id="open" type="button" x-ref="open" x-on:click="show()">open</button>
      <div id="modal" class="kxed-modal" x-show="open" x-bind:data-kxed-open="open" x-cloak><div class="kxed-modal-backdrop">backdrop</div>${panel}</div>
    </div>`
  const opened = await openPage(browser, body)
  const { page } = opened
  try {
    const marks = () => page.evaluate(() => [document.getElementById('cell').getAttribute('data-kxed-cell-focused'), document.getElementById('row').getAttribute('data-kxed-highlighted')])
    await page.waitForSelector('#modal:not([x-cloak])', { state: 'hidden' })
    await page.click('#cell')
    assert.deepEqual(await marks(), ['true', 'true'])
    await page.keyboard.press('Escape')
    assert.deepEqual(await marks(), [null, null])

    await page.click('#cell')
    // 用脚本点击，焦点留在单元格上。
    await page.evaluate(() => document.getElementById('open').click())
    await page.waitForSelector('#modal', { state: 'visible' })
    await page.keyboard.press('Escape')
    assert.deepEqual(await marks(), ['true', 'true'])
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
