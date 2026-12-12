import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { MODES, launch, open } from './support.mjs'

let browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

for (const fault of ['missing target', 'sequence gap', 'sequence gap with 502']) {
  test(`a patch with ${fault} remounts the page, keeps the draft and accepts the next click`, async () => {
    const opened = await open(browser, '/', MODES[0])
    const { page } = opened
    try {
      const draft = page.locator('#name')
      assert.equal(await draft.getAttribute('data-livecell-restore'), 'field:name', 'Start Foundation with KXED__LIVECELL__RECOVERY__ENABLED=true')
      const root = page.locator('[data-livecell-page]')
      const initialPage = await root.getAttribute('data-livecell-page')
      const retry = fault === 'sequence gap with 502'
      const remounts = []
      let patchTarget
      await page.evaluate(() => {
        window.addEventListener('livecell:remounted', (event) => (window.__kxedE2e.remounted = event.detail), { once: true })
      })
      await page.route('**/_livecell', async (route) => {
        if (route.request().method() !== 'POST') return route.continue()
        const message = route.request().postDataJSON()
        if (message.kind === 'remount') {
          remounts.push({ eventId: message.event_id, name: message.updates.find((update) => update.path === 'field:name')?.value })
          if (retry && remounts.length === 1) return route.fulfill({ status: 502, body: 'temporarily unavailable' })
        }
        if (patchTarget || message.kind !== 'event' || message.target !== 'increment') return route.continue()
        const response = await route.fetch()
        const body = await response.json()
        const patch = body.effects.find((effect) => effect.kind === 'patch')
        if (!patch) return route.fulfill({ response })
        patchTarget = patch.target
        // 先让服务端完成原动作，再键入尚未提交的值，保证重挂只能从浏览器取回草稿。
        await draft.fill('draft')
        if (fault === 'missing target') {
          await page.evaluate((target) => (document.getElementById('lc-' + target).id = 'missing-id'), patch.target)
        } else {
          patch.frame.base_seq += 9
          patch.frame.next_seq += 9
        }
        return route.fulfill({ response, json: body })
      })

      const [response] = await Promise.all([
        page.waitForResponse((res) => res.request().method() === 'POST' && new URL(res.url()).pathname === '/_livecell' && res.request().postDataJSON().kind === 'remount' && res.status() !== 502),
        assert.rejects(
          page.evaluate(() => window.$kxed.request.call('increment', [], { transport: 'post' })),
          /Livecell patch desynced/,
        ),
      ])
      assert.equal(response.status(), 200)
      const replacement = await response.json()
      assert.ok(patchTarget === initialPage && replacement.page && replacement.page !== initialPage)
      await page.waitForFunction(() => window.__kxedE2e.remounted?.restored > 0)
      assert.ok((await root.getAttribute('data-livecell-page')) === replacement.page)
      assert.ok(
        await root.evaluate((element) => {
          const pageId = element.dataset.livecellPage
          const region = document.getElementById('lc-' + pageId)
          return element.contains(region) && region.dataset.livecellId === pageId
        }),
      )
      assert.equal(await draft.inputValue(), 'draft')
      await page.locator('button[data-livecell-click="increment"]').click()
      await page.waitForFunction(() => document.querySelector('button[data-livecell-click="increment"]')?.textContent === 'Count 1')
      assert.equal(await draft.inputValue(), 'draft')
      assert.equal(remounts.length, retry ? 2 : 1)
      assert.ok(remounts[0].eventId && remounts.every(({ eventId, name }) => eventId === remounts[0].eventId && name === 'draft'))
      const expectedError = fault === 'missing target' ? 'Missing patch target ' + patchTarget : 'Failed to apply patch frame for ' + patchTarget
      const failures = await opened.failures()
      assert.ok(failures.includes('livecell:error: ' + expectedError))
      const unexpected = failures.filter((failure) => {
        if (failure === 'livecell:error: ' + expectedError || failure === 'livecell:error: Livecell patch desynced') return false
        return !(retry && /^(http 502: .*\/_livecell|console: .*502.*|livecell:error: Livecell HTTP 502)$/.test(failure))
      })
      assert.deepEqual(unexpected, [])
    } finally {
      await opened.close()
    }
  })
}
