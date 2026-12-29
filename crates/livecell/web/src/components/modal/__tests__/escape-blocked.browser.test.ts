import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { Browser } from 'playwright-core'
import { expectReached, launchBrowser, openPage } from '#tests/real-browser'

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const modal = (binding: string) => `
  <main data-livecell-page="p" data-livecell-push="none">
    <div x-data="kxedDisclosure({trigger: 'kxedActionTrigger', panel: 'kxedModalPanel'})">
      <button id="open" type="button" x-ref="kxedActionTrigger" x-on:click="show('first')">编辑</button>
      <div id="modal" class="kxed-modal" data-kxed-backdrop-close="" x-show="open" x-cloak ${binding}>
        <div class="kxed-modal-backdrop" data-kxed-backdrop-close=""></div>
        <div class="kxed-modal-panel" role="dialog" aria-label="编辑" aria-modal="true" tabindex="-1" x-ref="kxedModalPanel" x-on:keydown.tab="trap($event)">
          <input id="draft" aria-label="名称" value="原值">
        </div>
      </div>
    </div>
  </main>`

it.each([
  ['有未保存改动的弹窗', 'x-on:keydown.escape.window="escape($event)"', '新值', /unsaved changes/],
  ['不许按 Escape 关的弹窗', 'data-kxed-escape-close="false"', '原值', /does not close this dialog/],
])(
  '%s：按 Escape 不关，状态提示说明原因，焦点不动',
  async (_, binding, value, hint) => {
    const opened = await openPage(browser, modal(binding))
    const { page } = opened
    try {
      await page.click('#open')
      await expectReached(page, '', 'draft')
      await page.fill('#draft', value)
      await page.keyboard.press('Escape')
      await page.keyboard.press('Escape')
      // 连按两次只留最新一条。
      await expect.poll(() => page.getByRole('status', { name: hint }).count()).toBe(1)
      expect(await page.getByRole('status', { name: hint }).isVisible()).toBe(true)
      await expectReached(page, '#modal', true)
      await expectReached(page, '', 'draft')
      expect(await opened.failures()).toStrictEqual([])
    } finally {
      await opened.close()
    }
  },
  30_000,
)
