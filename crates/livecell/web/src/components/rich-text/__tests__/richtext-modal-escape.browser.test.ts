import type { Browser } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { WireMessage } from '#runtime/protocol/index'
import { expectReached, launchBrowser } from '#tests/real-browser'
import { editable, expectCarrier, field, loaded, within } from './richtext-page'

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

// 与 Rust 的动作弹窗一致：打开时服务端才渲染面板，编辑器又在面板挂上之后异步建好，晚于守卫记下的快照。
const PATH = '$ui:modal:body'
const region = (open: boolean) => `<main id="lc-p" data-livecell-page="p" data-livecell-endpoint="/custom" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="1" data-livecell-push="none">
    <div x-data="kxedDisclosure({trigger: 'kxedActionTrigger', path: '${PATH}', open: ${open}})">
      <button id="open" type="button" x-ref="kxedActionTrigger" x-on:click="show('entry')">编辑</button>
      <input type="hidden" x-ref="kxedModalState" data-livecell-model="field:${PATH}" data-livecell-debounce="0" value="${open}">
      <div id="modal" class="kxed-modal" data-livecell-key="modal:body" data-kxed-backdrop-close="" x-show="open" x-cloak x-on:keydown.escape.window="escape($event)">
        <div id="backdrop" class="kxed-modal-backdrop" data-kxed-backdrop-close="" x-on:click="dismiss()"></div>
        ${open ? `<div class="kxed-modal-panel" role="dialog" aria-modal="true" tabindex="-1" x-init="panelReady()"><input id="name" value="n">${field('body', { value: '<p>abc</p>' })}</div>` : ''}
      </div>
    </div>
  </main>`

it.each<[string, string, boolean]>([
  ['没改正文按 Escape 关闭', 'escape', false],
  ['没改正文点遮罩关闭', 'backdrop', false],
  ['改过正文按 Escape 拦下', 'escape', true],
])(
  '弹窗里的富文本：%s',
  async (_name, close, edited) => {
    await within(
      browser,
      region(false),
      async (page) => {
        await page.route('**/custom', (route) => {
          if (route.request().method() === 'GET') return route.fallback()
          const request = route.request().postDataJSON() as WireMessage
          return route.fulfill({ json: { version: 1, page: 'p', revision: 2, event_id: request.event_id, returns: [], assets: [], effects: [{ kind: 'morph', target: 'p', html: region(true) }] } })
        })
        await page.click('#open')
        await expectReached(page, '', 'name')
        await loaded(page)
        await editable(page).locator('p').waitFor()
        if (edited) {
          await editable(page).locator('p').click()
          await page.keyboard.type('X')
          await expectCarrier(page, /X/)
          await page.focus('#name')
        }
        if (close === 'escape') await page.keyboard.press('Escape')
        else await page.evaluate(() => window.element('#backdrop').click())
        if (edited) expect(await page.getAttribute('#modal', 'data-kxed-backdrop-blocked')).toBe('true')
        await expectReached(page, '#modal', edited)
      },
      { ready: false },
    )
  },
  30_000,
)
