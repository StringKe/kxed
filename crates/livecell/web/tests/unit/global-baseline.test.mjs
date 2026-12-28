import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

// 下游 raw_html 里没写任何 class 的元素也走全局基线：盒模型、表单控件字体与大小写。
const ASSETS = fileURLToPath(new URL('../../../assets/', import.meta.url))
const css = (...names) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

test('无 class 元素按 border-box 计尺寸，表单控件跟随页面字体', async () => {
  const opened = await openPage(browser, '<div style="font-family: Georgia; font-size: 18px"><div id="box" style="width: 200px; padding: 10px; border: 1px solid"></div><button id="btn">Save</button><input id="field"><select id="pick"><option>a</option></select><textarea id="area"></textarea></div>', {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css') } },
  })
  try {
    const got = await opened.page.evaluate(() => {
      const style = (id) => getComputedStyle(document.getElementById(id))
      return {
        width: document.getElementById('box').getBoundingClientRect().width,
        fonts: ['btn', 'field', 'pick', 'area'].map((id) => `${style(id).fontFamily} ${style(id).fontSize}`),
      }
    })
    assert.equal(got.width, 200)
    assert.deepEqual(got.fonts, Array(4).fill('Georgia 18px'))
  } finally {
    await opened.close()
  }
})
