import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { Browser } from 'playwright-core'
import type { WireMessage } from '#runtime/protocol/index'
import { expectReached, launchBrowser, openPage } from '#tests/real-browser'

function modal(id: string) {
  const path = '$ui:modal:rename:' + id
  return `<div x-data="kxedDisclosure({path:'${path}',open:true})">
    <input type="hidden" x-ref="kxedModalState" data-livecell-model="field:${path}" value="true">
    <div id="modal-${id}" class="kxed-modal" x-show="open" x-bind:data-kxed-open="open" x-on:kxed:message-completed.dot.window="completed($event, 'rename')">
      <div class="kxed-modal-panel" role="dialog" aria-modal="true" tabindex="-1">
        <input id="draft-${id}" value="draft-${id}">
        <button id="submit-${id}" type="button" data-livecell-click="rename" data-livecell-params='["${id}"]' data-kxed-modal-path="${path}">保存</button>
      </div>
    </div>
  </div>`
}

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

it.each([
  ['1', '2'],
  ['21', '22'],
  ['9', '10'],
  ['1023', '4096'],
  ['11', '1'],
])(
  '同名动作失败时两份表单均保留，重试成功后保留行 %s，只关闭提交行 %s',
  async (other, submitted) => {
    const body = `<main id="lc-p" data-livecell-page="p" data-livecell-endpoint="/live" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="1" data-livecell-push="none">${modal(other)}${modal(submitted)}</main>`
    const caps = { protocol: 1, transport: ['post'] }
    const opened = await openPage(browser, body, { files: { '/live': { type: 'application/json', body: JSON.stringify(caps) } } })
    try {
      const { page } = opened
      let revision = 1
      const calls: WireMessage['calls'] = []
      await page.route('**/live', (route) => {
        if (route.request().method() === 'GET') return route.fulfill({ json: caps })
        const payload: WireMessage = route.request().postDataJSON()
        calls.push(...payload.calls)
        const effects = calls.length === 1 ? [{ kind: 'validation', errors: { name: ['Required'] } }] : []
        return route.fulfill({ json: { version: 1, page: 'p', revision: ++revision, event_id: payload.event_id, returns: [], assets: [], effects } })
      })
      await page.fill(`#draft-${submitted}`, '重试时保留')
      await page.click(`#submit-${submitted}`)
      await page.locator('[data-livecell-revision="2"]').waitFor({ state: 'attached' })
      await expectReached(page, `#modal-${other}`, true)
      await expectReached(page, `#modal-${submitted}`, true)
      expect(await page.inputValue(`#draft-${submitted}`)).toBe('重试时保留')
      await page.click(`#submit-${submitted}`)
      await expectReached(page, `#modal-${submitted}`, false)
      expect(await page.isVisible(`#modal-${other}`)).toBe(true)
      expect(await page.inputValue(`#draft-${other}`)).toBe(`draft-${other}`)
      expect(calls.map((call) => call.params)).toStrictEqual([[submitted], [submitted]])
      expect(await opened.failures()).toStrictEqual([])
    } finally {
      await opened.close()
    }
  },
  30_000,
)
