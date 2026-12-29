import type { Browser } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

// 收起的弹窗也在页面里：动作弹窗只剩外层，帮助弹窗连同 aria-modal 面板一起留着。弹窗关掉了「按 Escape 收起」，按键才会轮到表格来判断。
it.each([
  ['动作弹窗', "kxedDisclosure({trigger: 'open'})", ''],
  ['帮助弹窗', "kxedDisclosure({trigger: 'open', panel: 'panel'})", '<div role="dialog" aria-modal="true" tabindex="-1" x-ref="panel">help</div>'],
])('%s收起时按 Escape 清掉聚焦的单元格和行，打开时保留', async (_name, scope, panel) => {
  const body = `
    <table class="kxed-table"><tbody class="kxed-table-body"><tr id="row" class="kxed-table-row" data-row-key="1"><td id="cell" class="kxed-table-cell">ORDER-1</td></tr></tbody></table>
    <div x-data="${scope}">
      <button id="open" type="button" x-ref="open" x-on:click="show()">open</button>
      <div id="modal" class="kxed-modal" x-show="open" x-bind:data-kxed-open="open" x-cloak><div class="kxed-modal-backdrop">backdrop</div>${panel}</div>
    </div>`
  const opened = await openPage(browser, body)
  const { page } = opened
  try {
    const marks = () => page.evaluate(() => [window.element('#cell').getAttribute('data-kxed-cell-focused'), window.element('#row').getAttribute('data-kxed-highlighted')])
    await page.waitForSelector('#modal:not([x-cloak])', { state: 'hidden' })
    await page.click('#cell')
    expect(await marks()).toStrictEqual(['true', 'true'])
    await page.keyboard.press('Escape')
    expect(await marks()).toStrictEqual([null, null])

    await page.click('#cell')
    // 用脚本点击，焦点留在单元格上。
    await page.evaluate(() => window.element('#open').click())
    await page.waitForSelector('#modal', { state: 'visible' })
    await page.keyboard.press('Escape')
    expect(await marks()).toStrictEqual(['true', 'true'])
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
