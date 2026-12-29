import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { Browser } from 'playwright-core'
import type { WireMessage } from '#runtime/protocol/index'
import { MODES, launch, open } from './support'

type ProbeWindow = typeof window & { __kxedE2e: { remounted: { restored: number } | undefined } }

interface PatchEffect {
  kind: string
  target: string
  frame: { base_seq: number; next_seq: number }
}

let browser: Browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

for (const fault of ['missing target', 'sequence gap', 'sequence gap with 502']) {
  it(`补丁出现 ${fault} 时页面 remount，草稿保留，下一次点击照常生效`, async () => {
    const opened = await open(browser, '/', MODES[0])
    const { page } = opened
    try {
      const draft = page.locator('#name')
      expect(await draft.getAttribute('data-livecell-restore'), '启动 Foundation 时要设 KXED__LIVECELL__RECOVERY__ENABLED=true').toBe('field:name')
      const root = page.locator('[data-livecell-page]')
      const initialPage = await root.getAttribute('data-livecell-page')
      const retry = fault === 'sequence gap with 502'
      const remounts: { eventId: string; name: unknown }[] = []
      let patchTarget: string | undefined
      await page.evaluate(() => {
        window.addEventListener('livecell:remounted', (event) => ((window as ProbeWindow).__kxedE2e.remounted = (event as CustomEvent<{ restored: number }>).detail), { once: true })
      })
      await page.route('**/_livecell', async (route) => {
        if (route.request().method() !== 'POST') return route.continue()
        const message: WireMessage = route.request().postDataJSON()
        if (message.kind === 'remount') {
          remounts.push({ eventId: message.event_id, name: message.updates.find((update) => update.path === 'field:name')?.value })
          if (retry && remounts.length === 1) return route.fulfill({ status: 502, body: 'temporarily unavailable' })
        }
        if (patchTarget || message.kind !== 'event' || message.target !== 'increment') return route.continue()
        const response = await route.fetch()
        const body: { effects: PatchEffect[] } = await response.json()
        const patch = body.effects.find((effect) => effect.kind === 'patch')
        if (!patch) return route.fulfill({ response })
        patchTarget = patch.target
        // 先让服务端完成原动作，再键入尚未提交的值，保证重挂只能从浏览器取回草稿。
        await draft.fill('draft')
        if (fault === 'missing target') {
          await page.evaluate((target) => (window.defined(document.getElementById('lc-' + target)).id = 'missing-id'), patch.target)
        } else {
          patch.frame.base_seq += 9
          patch.frame.next_seq += 9
        }
        return route.fulfill({ response, json: body })
      })

      const [response] = await Promise.all([
        page.waitForResponse((res) => res.request().method() === 'POST' && new URL(res.url()).pathname === '/_livecell' && res.request().postDataJSON().kind === 'remount' && res.status() !== 502),
        expect(page.evaluate(() => window.$kxed.request.call('increment', [], { transport: 'post' }))).rejects.toThrow(/Livecell patch desynced/),
      ])
      expect(response.status()).toBe(200)
      const replacement: { page?: string } = await response.json()
      expect(patchTarget === initialPage && replacement.page && replacement.page !== initialPage).toBeTruthy()
      await page.waitForFunction(() => ((window as ProbeWindow).__kxedE2e.remounted?.restored ?? 0) > 0)
      expect((await root.getAttribute('data-livecell-page')) === replacement.page).toBeTruthy()
      expect(
        await root.evaluate((element: HTMLElement) => {
          const pageId = element.dataset.livecellPage
          const region = window.defined(document.getElementById('lc-' + pageId))
          return element.contains(region) && region.dataset.livecellId === pageId
        }),
      ).toBeTruthy()
      expect(await draft.inputValue()).toBe('draft')
      await page.locator('button[data-livecell-click="increment"]').click()
      await page.waitForFunction(() => document.querySelector('button[data-livecell-click="increment"]')?.textContent === 'Count 1')
      expect(await draft.inputValue()).toBe('draft')
      expect(remounts.length).toBe(retry ? 2 : 1)
      expect(remounts[0]?.eventId && remounts.every(({ eventId, name }) => eventId === remounts[0]?.eventId && name === 'draft')).toBeTruthy()
      const expectedError = fault === 'missing target' ? 'Missing patch target ' + patchTarget : 'Failed to apply patch frame for ' + patchTarget
      const failures = await opened.failures()
      expect(failures.includes('livecell:error: ' + expectedError)).toBeTruthy()
      const unexpected = failures.filter((failure) => {
        if (failure === 'livecell:error: ' + expectedError || failure === 'livecell:error: Livecell patch desynced') return false
        return !(retry && /^(http 502: .*\/_livecell|console: .*502.*|livecell:error: Livecell HTTP 502)$/.test(failure))
      })
      expect(unexpected).toStrictEqual([])
    } finally {
      await opened.close()
    }
  })
}
