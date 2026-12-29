import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
import { ASSETS, WEB } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const sheets = [
  ...['tokens', 'tokens-components', 'motion', 'livecell', 'components', 'surface', 'buttons'].map((name) => readFileSync(ASSETS + name + '.css', 'utf8')),
  // 功能开关页的样式在 plugins 包，开关是 button，只能用全局定义的变量。
  readFileSync(WEB + '../../plugins/src/settings/fly/flags/features.css', 'utf8'),
].join('\n')
let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

it('功能开关关闭态的轨道不透明，亮暗两色都与表单 Switch 同色', async () => {
  const body = `<button type="button" role="switch" aria-checked="false" class="kxed-button kxed-features-switch" id="flag"></button>
    <input type="checkbox" role="switch" class="kxed-toggle" id="field">`
  const seen: string[] = []
  for (const scheme of ['light', 'dark']) {
    const opened = await openPage(browser, body, { head: `<style>${sheets}\n:root { color-scheme: ${scheme}; }</style>`, viewport: { width: 400, height: 200 } })
    try {
      const [flag, field] = await opened.page.evaluate(() => ['flag', 'field'].map((id) => getComputedStyle(window.element(`#${id}`)).backgroundColor))
      expect(flag, `${scheme}: ${flag}`).toMatch(/^rgb\(/)
      expect(flag, scheme).toBe(field)
      seen.push(flag)
    } finally {
      await opened.close()
    }
  }
  expect(seen[0]).not.toBe(seen[1])
})
