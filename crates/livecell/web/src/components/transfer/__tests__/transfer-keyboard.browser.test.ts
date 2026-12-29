import { expect, it } from 'vite-plus/test'
import type { WireMessage } from '#runtime/protocol/wire'
import { useBrowser } from '#tests/within'

const within = useBrowser()

const CAPS = { protocol: 1, transport: ['post'] }
const OPTIONS = { files: { '/live': { type: 'application/json', body: JSON.stringify(CAPS) } } }

const item = (value: string, label: string) => `<li><label><input type="checkbox" value="${value}" data-kxed-transfer-item="">${label}</label></li>`
const panel = (side: string, title: string, items: string, count: number) => `
  <section class="kxed-transfer-panel" data-kxed-side="${side}" aria-labelledby="members-${side}-title">
    <div class="kxed-transfer-header"><input type="checkbox" aria-label="Select all in ${title}" data-kxed-transfer-all=""><span id="members-${side}-title">${title}</span><span data-kxed-transfer-count="${count}">${count}</span></div>
    <ul aria-labelledby="members-${side}-title">${items}</ul>
  </section>`
const move = (to: string, title: string) => `<button type="button" aria-label="Move to ${title}" disabled data-kxed-transfer-move="${to}">&gt;</button>`

// 与 SDUI Transfer 的输出同构。
const body = `
  <main id="lc-p" data-livecell-page="p" data-livecell-endpoint="/live" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="1" data-livecell-push="none">
    <div class="kxed-transfer" role="group" aria-label="Members" data-kxed-value='["c"]' data-livecell-transfer="members">
      ${panel('source', 'Available', item('a', 'Alice') + item('b', 'Bob'), 2)}
      <div class="kxed-transfer-actions">${move('target', 'Chosen')}${move('source', 'Available')}</div>
      ${panel('target', 'Chosen', item('c', 'Carol'), 1)}
    </div>
  </main>`

it('空格勾选全部与单项、计数与移动键随之变化，Enter 把勾选项整组移过去', async () => {
  await within(
    body,
    async (page) => {
      const requests: WireMessage[] = []
      await page.route('**/live', (route) => {
        if (route.request().method() === 'GET') return route.fulfill({ json: CAPS })
        const payload: WireMessage = route.request().postDataJSON()
        requests.push(payload)
        return route.fulfill({ json: { version: 1, page: 'p', revision: 1 + requests.length, event_id: payload.event_id, returns: [], assets: [], effects: [] } })
      })
      const all = page.getByRole('checkbox', { name: 'Select all in Available' })
      const bob = page.getByRole('checkbox', { name: 'Bob' })
      const forward = page.getByRole('button', { name: 'Move to Chosen' })
      const count = page.locator('[data-kxed-side="source"] [data-kxed-transfer-count]')

      await all.focus()
      await page.keyboard.press('Space')
      expect(await count.textContent()).toBe('2/2')
      expect(await forward.isEnabled()).toBe(true)

      await page.keyboard.press('Tab')
      await page.keyboard.press('Tab')
      expect(await bob.evaluate((element) => element === document.activeElement)).toBe(true)
      await page.keyboard.press('Space')
      expect(await count.textContent()).toBe('1/2')
      expect(await all.evaluate((element: HTMLInputElement) => element.indeterminate)).toBe(true)

      await page.keyboard.press('Tab')
      expect(await forward.evaluate((element) => element === document.activeElement)).toBe(true)
      await page.keyboard.press('Enter')
      await expect.poll(() => requests.flatMap((request) => request.calls).map((call) => call.params)).toStrictEqual([['members', ['c', 'a']]])
      await page.getByRole('log').getByText('1 item moved', { exact: true }).waitFor()
    },
    OPTIONS,
  )
})
