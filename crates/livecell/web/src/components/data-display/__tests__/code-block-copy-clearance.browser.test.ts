import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

// 结构与 sdui/display/code.rs 的 Code::block(..).copyable() 渲染一致；放进 flex 行里让块收缩到内容宽，与卡片内的实际排版一样。
const css = (...names: string[]) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const block = `<div style="display:flex"><div class="kxed-code-block"><pre class="kxed-code-pre"><code id="code">http://localhost:18040</code></pre><button type="button" class="kxed-action-icon" id="copy" data-kxed-copy-button aria-label="Copy">c</button></div></div>`

for (const dir of ['ltr', 'rtl']) {
  it(`可复制代码块的复制键不压住短内容末尾（${dir}）`, async () => {
    const opened = await openPage(browser, `<div dir="${dir}">${block}</div>`, {
      runtime: false,
      head: '<link rel="stylesheet" href="/ux.css">',
      viewport: { width: 1440, height: 400 },
      files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'buttons.css', 'data-display.css') } },
    })
    try {
      const { text, button } = await opened.page.evaluate(() => {
        const range = document.createRange()
        range.selectNodeContents(window.element('#code'))
        const t = range.getBoundingClientRect()
        const b = window.element('#copy').getBoundingClientRect()
        return { text: { left: t.left, right: t.right }, button: { left: b.left, right: b.right } }
      })
      if (dir === 'ltr') expect(text.right <= button.left, `文字 ${text.right} 压到复制键 ${button.left}`).toBeTruthy()
      else expect(text.left >= button.right, `文字 ${text.left} 压到复制键 ${button.right}`).toBeTruthy()
    } finally {
      await opened.close()
    }
  })
}
