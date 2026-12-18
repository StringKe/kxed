import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

// 结构与 sdui/display/code.rs 的 Code::block(..).copyable() 渲染一致；放进 flex 行里让块收缩到内容宽，与卡片内的实际排版一样。
const ASSETS = fileURLToPath(new URL('../../assets/', import.meta.url))
const css = (...names) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const block = `<div style="display:flex"><div class="kxed-code-block"><pre class="kxed-code-pre"><code id="code">http://localhost:18040</code></pre><span class="kxed-action-tooltip"><button type="button" class="kxed-action-icon" id="copy" data-kxed-copy-button aria-label="Copy">c</button></span></div></div>`

for (const dir of ['ltr', 'rtl']) {
  test(`可复制代码块的复制键不压住短内容末尾（${dir}）`, async () => {
    const opened = await openPage(browser, `<div dir="${dir}">${block}</div>`, {
      runtime: false,
      head: '<link rel="stylesheet" href="/ux.css">',
      viewport: { width: 1440, height: 400 },
      files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'buttons.css', 'data-display.css') } },
    })
    try {
      const { text, button } = await opened.page.evaluate(() => {
        const range = document.createRange()
        range.selectNodeContents(document.getElementById('code'))
        const t = range.getBoundingClientRect()
        const b = document.getElementById('copy').getBoundingClientRect()
        return { text: { left: t.left, right: t.right }, button: { left: b.left, right: b.right } }
      })
      if (dir === 'ltr') assert.ok(text.right <= button.left, `文字 ${text.right} 压到复制键 ${button.left}`)
      else assert.ok(text.left >= button.right, `文字 ${text.left} 压到复制键 ${button.right}`)
    } finally {
      await opened.close()
    }
  })
}
