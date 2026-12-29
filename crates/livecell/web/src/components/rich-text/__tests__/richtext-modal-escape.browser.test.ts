import type { Browser, Page } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { WireMessage } from '#runtime/protocol/index'
import { expectReached, launchBrowser } from '#tests/real-browser'
import { aceSet, aceValue, editable, expectCarrier, field, loaded, toHtml, within } from './richtext-page'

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

const opening = (run: (page: Page) => Promise<void>) =>
  within(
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
      await run(page)
    },
    { ready: false },
  )

it('弹窗里的 HTML 代码框：第一次 Escape 只退出编辑，第二次才关弹窗', async () => {
  await opening(async (page) => {
    await toHtml(page)
    await expect.poll(() => aceValue(page)).toBe('<p>abc</p>')
    await page.locator('.ace_content').click({ force: true })
    // Ace 在 mousedown 后还排了一次补焦点的 0ms 定时器：让它先跑完，否则它会把 Escape 移出的焦点拉回代码框。
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve)))
    await page.keyboard.press('Escape')
    await expectReached(page, '#modal', true)
    expect(await page.getByRole('group', { name: 'body htmlMode' }).evaluate((element) => element === document.activeElement)).toBe(true)
    await page.keyboard.press('Escape')
    await expectReached(page, '#modal', false)
  })
}, 30_000)

it.each<[string, string, string]>([
  ['没改正文按 Escape 关闭', 'escape', 'nothing'],
  ['没改正文点遮罩关闭', 'backdrop', 'nothing'],
  ['改过正文按 Escape 拦下', 'escape', 'typed'],
  ['只切到 HTML 源码按 Escape 关闭', 'escape', 'source'],
  ['只切到 HTML 源码点遮罩关闭', 'backdrop', 'source'],
  ['改过 HTML 源码按 Escape 拦下', 'escape', 'sourceTyped'],
])(
  '弹窗里的富文本：%s',
  async (_name, close, did) => {
    const edited = did === 'typed' || did === 'sourceTyped'
    await opening(async (page) => {
      if (did === 'typed') {
        await editable(page).locator('p').click()
        await page.keyboard.type('X')
      }
      if (did === 'source' || did === 'sourceTyped') {
        await toHtml(page)
        await expect.poll(() => aceValue(page)).toBe('<p>abc</p>')
      }
      if (did === 'sourceTyped') await aceSet(page, '<p>abcX</p>')
      if (edited) await expectCarrier(page, /X/)
      await page.focus('#name')
      if (close === 'escape') await page.keyboard.press('Escape')
      else await page.evaluate(() => window.element('#backdrop').click())
      if (edited) expect(await page.getAttribute('#modal', 'data-kxed-backdrop-blocked')).toBe('true')
      await expectReached(page, '#modal', edited)
    })
  },
  30_000,
)
