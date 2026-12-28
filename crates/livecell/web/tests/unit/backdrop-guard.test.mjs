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
    let current = 'csv'
    for (const edits of [1, 0, 2, 3, 4]) {
      const initial = current
      await page.click('#open')
      await reaches(page, '#modal', true)
      for (let i = 0; i < edits; i++) {
        current = current === 'csv' ? 'xlsx' : 'csv'
        await page.selectOption('.format', current)
        await page.evaluate(() => document.activeElement?.blur())
        // 服务端确认会把 defaultSelected 同步为新值。
        const echoed = await page.evaluate((html) => {
          window.Kxed.patchDomTree(document.getElementById('modal'), html)
          const select = document.querySelector('.format')
          for (const option of select.options) option.defaultSelected = option.selected
          return { dirty: document.getElementById('modal').getAttribute('data-kxed-form-dirty'), value: select.value }
        }, modal(current))
        assert.deepEqual(echoed, { dirty: null, value: current })
      }
      const blocked = await page.evaluate(() => {
        const backdrop = document.getElementById('backdrop')
        return !backdrop.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true }))
      })
      assert.equal(blocked, initial !== current, JSON.stringify({ initial, edits, current }))
      if (blocked) {
        assert.equal(await page.getAttribute('#modal', 'data-kxed-backdrop-blocked'), 'true')
        await reaches(page, '#modal', true)
        await page.click('#cancel')
      }
      await reaches(page, '#modal', false)
    }
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
