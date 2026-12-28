import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

const ASSETS = fileURLToPath(new URL('../../../assets/', import.meta.url))
const css = (...names) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const form = (dir) => `
  <form class="kxed-account-form" dir="${dir}" id="form" style="width: 24rem">
    <div class="kxed-field"><label class="kxed-label" for="pw">Password</label><div class="kxed-input-wrap"><input class="kxed-input" id="pw" type="password"></div></div>
    <div class="kxed-field kxed-field-inline kxed-checkbox-field" id="remember">
      <input class="kxed-checkbox" id="remember-box" type="checkbox" name="remember" value="1">
      <label for="remember-box" class="kxed-label" id="remember-label">Remember me</label>
    </div>
    <div class="kxed-field kxed-field-inline kxed-checkbox-field" id="other">
      <input class="kxed-checkbox" id="other-box" type="checkbox" name="terms" value="1">
      <label for="other-box" class="kxed-label">Accept terms</label>
    </div>
    <button type="submit">Sign in</button>
  </form>`

for (const [dir, viewport] of [
  ['ltr', 1440],
  ['ltr', 390],
  ['rtl', 1440],
]) {
  test(`「记住我」靠表单行尾（${dir}，${viewport}px），勾选框仍在文字前，点击文字仍能勾选`, async () => {
    const opened = await openPage(browser, form(dir), {
      runtime: false,
      head: '<link rel="stylesheet" href="/ux.css">',
      viewport: { width: viewport, height: 600 },
      files: {
        '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'components.css', 'account-form.css') },
      },
    })
    try {
      const m = await opened.page.evaluate(() => {
        const rect = (sel) => document.querySelector(sel).getBoundingClientRect().toJSON()
        return { form: rect('#form'), remember: rect('#remember'), box: rect('#remember-box'), label: rect('#remember-label'), other: rect('#other') }
      })
      if (dir === 'ltr') {
        assert.ok(Math.abs(m.label.right - m.form.right) <= 0.5, `记住我文字右缘 ${m.label.right} 未贴表单右缘 ${m.form.right}`)
        assert.ok(m.box.left < m.label.left, '勾选框应在文字左侧')
        assert.ok(Math.abs(m.other.left - m.form.left) <= 0.5, '其他勾选项仍靠行首')
      } else {
        assert.ok(Math.abs(m.label.left - m.form.left) <= 0.5, `RTL 下记住我文字左缘 ${m.label.left} 未贴表单左缘 ${m.form.left}`)
        assert.ok(m.box.left > m.label.left, 'RTL 下勾选框应在文字右侧')
      }
      await opened.page.click('#remember-label')
      assert.equal(await opened.page.$eval('#remember-box', (el) => el.checked), true)
    } finally {
      await opened.close()
    }
  })
}
