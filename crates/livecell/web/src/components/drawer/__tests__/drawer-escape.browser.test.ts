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

const drawer = (backdrop: string) => `
  <main data-livecell-page="p" data-livecell-push="none">
    <div class="kxed-drawer-scope" x-data='kxedDrawer({"path":"edit","open":false,"live":false})' x-effect="kxedSync()">
      <input type="hidden" value="false" x-ref="kxedDrawerState" data-livecell-restore="field:edit">
      <button id="open" type="button" x-ref="kxedDrawerTrigger" x-on:click="kxedSet(true)">编辑</button>
      <div id="drawer" class="kxed-drawer" data-livecell-validate-scope data-kxed-backdrop-close="${backdrop}" x-show="kxedOpen()" x-cloak>
        <div class="kxed-drawer-backdrop" data-kxed-backdrop-close="${backdrop}"></div>
        <div class="kxed-drawer-panel" role="dialog" aria-modal="true" tabindex="-1" x-ref="kxedDrawerPanel" x-on:keydown.tab="kxedTrap($event)" x-on:keydown.escape.window="kxedEscape($event)">
          <input id="draft" value="原值">
        </div>
      </div>
    </div>
  </main>`

async function open(backdrop: string) {
  const opened = await openPage(browser, drawer(backdrop))
  await opened.page.click('#open')
  await expectReached(opened.page, '', 'draft')
  return opened
}

// 带输入框的抽屉默认就是 "false"（不许点遮罩关闭），没改动时 Escape 仍要能关。
it.each([
  ['false', true],
  ['true', false],
])(
  '抽屉 data-kxed-backdrop-close="%s"：没改动按 Escape 关闭，有改动时拦下 = %s',
  async (backdrop, guarded) => {
    const clean = await open(backdrop)
    try {
      await clean.page.keyboard.press('Escape')
      await expectReached(clean.page, '#drawer', false)
      expect(await clean.failures()).toStrictEqual([])
    } finally {
      await clean.close()
    }

    const dirty = await open(backdrop)
    try {
      await dirty.page.fill('#draft', '新值')
      await dirty.page.keyboard.press('Escape')
      if (guarded) expect(await dirty.page.getAttribute('#drawer', 'data-kxed-backdrop-blocked')).toBe('true')
      await expectReached(dirty.page, '#drawer', guarded)
      expect(await dirty.failures()).toStrictEqual([])
    } finally {
      await dirty.close()
    }
  },
  30_000,
)
