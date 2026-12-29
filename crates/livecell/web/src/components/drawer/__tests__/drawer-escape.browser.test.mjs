import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage, reaches } from '#tests/real-browser'

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const drawer = (backdrop) => `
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

async function open(backdrop) {
  const opened = await openPage(browser, drawer(backdrop))
  await opened.page.click('#open')
  await reaches(opened.page, '', 'draft')
  return opened
}

// 带输入框的抽屉默认就是 "false"（不许点遮罩关闭），没改动时 Escape 仍要能关。
test.each([
  ['false', true],
  ['true', false],
])(
  '抽屉 data-kxed-backdrop-close="%s"：没改动按 Escape 关闭，有改动时拦下 = %s',
  async (backdrop, guarded) => {
    const clean = await open(backdrop)
    try {
      await clean.page.keyboard.press('Escape')
      await reaches(clean.page, '#drawer', false)
      assert.deepEqual(await clean.failures(), [])
    } finally {
      await clean.close()
    }

    const dirty = await open(backdrop)
    try {
      await dirty.page.fill('#draft', '新值')
      await dirty.page.keyboard.press('Escape')
      if (guarded) assert.equal(await dirty.page.getAttribute('#drawer', 'data-kxed-backdrop-blocked'), 'true')
      await reaches(dirty.page, '#drawer', guarded)
      assert.deepEqual(await dirty.failures(), [])
    } finally {
      await dirty.close()
    }
  },
  30_000,
)
