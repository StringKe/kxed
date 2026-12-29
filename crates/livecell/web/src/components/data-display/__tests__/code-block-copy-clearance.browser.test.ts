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

it('单行可复制代码块的文字、复制键与同行徽标中线一致，文字用 12px 的主题等宽字体', async () => {
  const row = `<div class="kxed-group" style="--kxed-group-align:center"><span class="kxed-badge" id="badge" data-kxed-size="md">主域名</span>${block}</div>`
  const opened = await openPage(browser, row, {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css">',
    viewport: { width: 1440, height: 400 },
    files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'buttons.css', 'layouts.css', 'data-display.css') } },
  })
  try {
    const { middles, height, font, themeFont } = await opened.page.evaluate(() => {
      const middle = (rect: DOMRect) => rect.top + rect.height / 2
      const range = document.createRange()
      range.selectNodeContents(window.element('#code'))
      const { fontFamily, fontSize } = getComputedStyle(window.element('#code'))
      return {
        middles: { text: middle(range.getBoundingClientRect()), copy: middle(window.element('#copy').getBoundingClientRect()), badge: middle(window.element('#badge').getBoundingClientRect()) },
        height: window.element('.kxed-code-block').getBoundingClientRect().height,
        font: { fontFamily, fontSize },
        themeFont: getComputedStyle(document.documentElement).getPropertyValue('--kxed-font-mono'),
      }
    })
    expect(Math.abs(middles.copy - middles.text), `复制键中线 ${middles.copy}，文字中线 ${middles.text}`).toBeLessThanOrEqual(1)
    expect(Math.abs(middles.copy - middles.badge), `复制键中线 ${middles.copy}，徽标中线 ${middles.badge}`).toBeLessThanOrEqual(1)
    expect(height).toBeCloseTo(38.6, 0)
    expect(font).toStrictEqual({ fontFamily: themeFont, fontSize: '12px' })
  } finally {
    await opened.close()
  }
})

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
