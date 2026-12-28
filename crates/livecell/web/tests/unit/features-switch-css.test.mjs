import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

const file = (path) => readFileSync(new URL(path, import.meta.url), 'utf8')
const sheets = [
  ...['tokens', 'tokens-components', 'motion', 'livecell', 'components', 'surface', 'buttons'].map((name) => file(`../../../assets/${name}.css`)),
  // 功能开关页的样式在 plugins 包，开关是 button，只能用全局定义的变量。
  file('../../../../plugins/src/settings/fly/flags/features.css'),
].join('\n')
let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

test('功能开关关闭态的轨道不透明，亮暗两色都与表单 Switch 同色', async () => {
  const body = `<button type="button" role="switch" aria-checked="false" class="kxed-button kxed-features-switch" id="flag"></button>
    <input type="checkbox" role="switch" class="kxed-toggle" id="field">`
  const seen = []
  for (const scheme of ['light', 'dark']) {
    const opened = await openPage(browser, body, { head: `<style>${sheets}\n:root { color-scheme: ${scheme}; }</style>`, viewport: { width: 400, height: 200 } })
    try {
      const [flag, field] = await opened.page.evaluate(() => ['flag', 'field'].map((id) => getComputedStyle(document.getElementById(id)).backgroundColor))
      assert.match(flag, /^rgb\(/, `${scheme}: ${flag}`)
      assert.equal(flag, field, scheme)
      seen.push(flag)
    } finally {
      await opened.close()
    }
  }
  assert.notEqual(seen[0], seen[1])
})
