import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { Browser } from 'playwright-core'
import { expectReached, launchBrowser, openPage } from '#tests/real-browser'

// F25：服务端确认改值后 morph 会清掉脏标记并把 defaultSelected 同步成新值，遮罩守卫仍要以打开时的快照判断是否改过。
let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const modal = (selected: string) => `
  <div id="modal" class="kxed-modal" data-kxed-backdrop-close="" x-show="open">
    <div id="backdrop" class="kxed-modal-backdrop" data-kxed-backdrop-close="" x-on:click="dismiss()"></div>
    <div class="kxed-modal-panel" role="dialog" aria-modal="true" tabindex="-1" x-ref="kxedModalPanel">
      <select class="format"><option value="csv"${selected === 'csv' ? ' selected' : ''}>CSV</option><option value="xlsx"${selected === 'xlsx' ? ' selected' : ''}>Excel</option></select>
      <button id="cancel" type="button" x-on:click="dismiss()">Cancel</button>
    </div>
  </div>`

it('服务端回传改后的值以后，表单弹窗仍按打开时的值拦截点遮罩关闭', async () => {
  const body = `<div x-data="kxedDisclosure({trigger: 'kxedActionTrigger', panel: 'kxedModalPanel'})">
    <button id="open" type="button" x-ref="kxedActionTrigger" x-on:click="show()">Export</button>${modal('csv')}</div>`
  const opened = await openPage(browser, body)
  const { page } = opened
  try {
    let current = 'csv'
    for (const edits of [1, 0, 2, 3, 4]) {
      const initial = current
      await page.click('#open')
      await expectReached(page, '#modal', true)
      for (let i = 0; i < edits; i++) {
        current = current === 'csv' ? 'xlsx' : 'csv'
        await page.selectOption('.format', current)
        await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur())
        // 服务端确认会把 defaultSelected 同步为新值。
        const echoed = await page.evaluate((html) => {
          window.defined(window.Kxed?.patchDomTree)(window.element('#modal'), html)
          const select = window.element<HTMLSelectElement>('.format')
          for (const option of select.options) option.defaultSelected = option.selected
          return { dirty: window.element('#modal').getAttribute('data-kxed-form-dirty'), value: select.value }
        }, modal(current))
        expect(echoed).toStrictEqual({ dirty: null, value: current })
      }
      const blocked = await page.evaluate(() => {
        const backdrop = window.element('#backdrop')
        return !backdrop.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true }))
      })
      expect(blocked, JSON.stringify({ initial, edits, current })).toBe(initial !== current)
      if (blocked) {
        expect(await page.getAttribute('#modal', 'data-kxed-backdrop-blocked')).toBe('true')
        await expectReached(page, '#modal', true)
        await page.click('#cancel')
      }
      await expectReached(page, '#modal', false)
    }
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
