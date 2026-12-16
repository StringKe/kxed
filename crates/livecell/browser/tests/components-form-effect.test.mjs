import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(body, run) {
  const opened = await openPage(browser, body)
  try {
    await run(opened.page)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
}

test('kxedFormEffect skips initial hydration overwrite, fills mapped fields and clears dependent fields on change', async () => {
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
      const effectEl = document.getElementById('effect')
      const rect = effectEl.getBoundingClientRect()
      return {
        platform: document.getElementById('platform').value,
        currency: document.getElementById('currency').value,
        invite: document.getElementById('invite_domain').value,
        width: rect.width,
        height: rect.height,
        hidden: effectEl.hidden,
      }
    })
    assert.deepEqual(initial, {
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
      platform: document.getElementById('platform').value,
      currency: document.getElementById('currency').value,
      invite: document.getElementById('invite_domain').value,
    }))
    assert.deepEqual(afterChange, {
      platform: 'sports',
      currency: 'BRL',
      invite: '',
    })
  })
})
