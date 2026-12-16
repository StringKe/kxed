import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage, reaches } from './support/real-browser.mjs'

// F25：服务端确认改值后 morph 会清掉脏标记并把 defaultSelected 同步成新值，遮罩守卫仍要以打开时的快照判断是否改过。
let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const modal = (selected) => `
  <div id="modal" class="kxed-modal" data-kxed-backdrop-close="" x-show="open">
    <div id="backdrop" class="kxed-modal-backdrop" data-kxed-backdrop-close="" x-on:click="dismiss()"></div>
    <div class="kxed-modal-panel" role="dialog" aria-modal="true" tabindex="-1" x-ref="kxedModalPanel">
      <select class="format"><option value="csv"${selected === 'csv' ? ' selected' : ''}>CSV</option><option value="xlsx"${selected === 'xlsx' ? ' selected' : ''}>Excel</option></select>
      <button id="cancel" type="button" x-on:click="dismiss()">Cancel</button>
    </div>
  </div>`

test('form modal stays guarded after the server echoes the edited value back', async () => {
  const body = `<div x-data="kxedDisclosure({trigger: 'kxedActionTrigger', panel: 'kxedModalPanel'})">
    <button id="open" type="button" x-ref="kxedActionTrigger" x-on:click="show()">Export</button>${modal('csv')}</div>`
  const opened = await openPage(browser, body)
  const { page } = opened
  try {
    const clickBackdrop = () => page.evaluate(() => document.getElementById('backdrop').click())
    await page.click('#open')
    await reaches(page, '#modal', true)
    await page.selectOption('.format', 'xlsx')
    await page.evaluate(() => document.activeElement?.blur())

    // 服务端回写：真实 morph 剥掉脏标记；确认后的 SetBoolProp 会把 defaultSelected 同步成 xlsx，页面拿不到确认入口，这里直接写。
    await page.evaluate((html) => {
      window.Kxed.patchDomTree(document.getElementById('modal'), html)
      for (const option of document.querySelector('.format').options) option.defaultSelected = option.selected
    }, modal('xlsx'))
    const echoed = await page.evaluate(() => ({
      dirty: document.getElementById('modal').getAttribute('data-kxed-form-dirty'),
      defaults: Array.from(document.querySelector('.format').options, (option) => option.defaultSelected),
    }))
    assert.deepEqual(echoed, { dirty: null, defaults: [false, true] })

    await clickBackdrop()
    assert.equal(await page.getAttribute('#modal', 'data-kxed-backdrop-blocked'), 'true')
    await reaches(page, '#modal', true)

    // 显式取消后再打开，当前值就是新快照，点遮罩直接关闭。
    await page.click('#cancel')
    await reaches(page, '#modal', false)
    await page.click('#open')
    await reaches(page, '#modal', true)
    await clickBackdrop()
    await reaches(page, '#modal', false)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
