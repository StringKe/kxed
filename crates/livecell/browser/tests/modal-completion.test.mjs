import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage, reaches } from './support/real-browser.mjs'

function modal(id) {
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

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

test.each([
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
      const calls = []
      await page.route('**/live', (route) => {
        if (route.request().method() === 'GET') return route.fulfill({ json: caps })
        const payload = route.request().postDataJSON()
        calls.push(...payload.calls)
        const effects = calls.length === 1 ? [{ kind: 'validation', errors: { name: ['Required'] } }] : []
        return route.fulfill({ json: { version: 1, page: 'p', revision: ++revision, event_id: payload.event_id, returns: [], assets: [], effects } })
      })
      await page.fill(`#draft-${submitted}`, '重试时保留')
      await page.click(`#submit-${submitted}`)
      await page.locator('[data-livecell-revision="2"]').waitFor({ state: 'attached' })
      await reaches(page, `#modal-${other}`, true)
      await reaches(page, `#modal-${submitted}`, true)
      assert.equal(await page.inputValue(`#draft-${submitted}`), '重试时保留')
      await page.click(`#submit-${submitted}`)
      await reaches(page, `#modal-${submitted}`, false)
      assert.equal(await page.isVisible(`#modal-${other}`), true)
      assert.equal(await page.inputValue(`#draft-${other}`), `draft-${other}`)
      assert.deepEqual(
        calls.map((call) => call.params),
        [[submitted], [submitted]],
      )
      assert.deepEqual(await opened.failures(), [])
    } finally {
      await opened.close()
    }
  },
  30_000,
)
