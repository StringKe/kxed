import type { Browser, Page } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(body: string, run: (page: Page) => Promise<void>) {
  const opened = await openPage(browser, body)
  try {
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

it('kxedFormEffect 初次水合不覆盖已有值，源字段变化时回填映射字段并清空依赖字段', async () => {
  const effectConfig = JSON.stringify({
    watch: 'target_key',
    runOnInit: false,
    actions: [
      { kind: 'clear', target: 'invite_domain' },
      {
        kind: 'fillFields',
        mapping: {
          site_a: { platform: 'igaming', currency: 'USD' },
          site_b: { platform: 'sports', currency: 'BRL' },
        },
      },
    ],
  }).replace(/"/g, '&quot;')

  const html = `
    <main data-livecell-page="demo" data-livecell-revision="1">
      <div id="lc-demo" data-livecell-validate-scope="true">
        <select id="target_key" data-livecell-model="field:target_key">
          <option value="site_a" selected>Site A</option>
          <option value="site_b">Site B</option>
        </select>
        <input id="platform" data-livecell-model="field:platform" value="existing_custom">
        <input id="currency" data-livecell-model="field:currency" value="EUR">
        <input id="invite_domain" data-livecell-model="field:invite_domain" value="keep.example.com">
        <span id="effect" hidden aria-hidden="true" data-kxed-form-effect="${effectConfig}" x-data="kxedFormEffect()" x-effect="sync()"></span>
      </div>
    </main>`

  await within(html, async (page) => {
    // 初载水合不能覆盖已有值，且节点隐藏零视觉占位。
    const initial = await page.evaluate(() => {
      const effectEl = window.element('#effect')
      const rect = effectEl.getBoundingClientRect()
      return {
        platform: window.element<HTMLInputElement>('#platform').value,
        currency: window.element<HTMLInputElement>('#currency').value,
        invite: window.element<HTMLInputElement>('#invite_domain').value,
        width: rect.width,
        height: rect.height,
        hidden: effectEl.hidden,
      }
    })
    expect(initial).toStrictEqual({
      platform: 'existing_custom',
      currency: 'EUR',
      invite: 'keep.example.com',
      width: 0,
      height: 0,
      hidden: true,
    })

    // 用户切换源字段后，自动回填映射字段并清空依赖字段。
    await page.selectOption('#target_key', 'site_b')
    const afterChange = await page.evaluate(() => ({
      platform: window.element<HTMLInputElement>('#platform').value,
      currency: window.element<HTMLInputElement>('#currency').value,
      invite: window.element<HTMLInputElement>('#invite_domain').value,
    }))
    expect(afterChange).toStrictEqual({
      platform: 'sports',
      currency: 'BRL',
      invite: '',
    })
  })
})
