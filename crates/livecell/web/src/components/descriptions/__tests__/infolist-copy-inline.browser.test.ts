import { readFileSync } from 'node:fs'
import type { Browser, Page } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const css = (name: string) => readFileSync(ASSETS + name + '.css', 'utf8')
const sheets = ['tokens', 'tokens-components', 'motion', 'livecell', 'components', 'surface', 'buttons', 'infolist']
let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const rect = (page: Page, selector: string) => page.locator(selector).evaluate((el) => el.getBoundingClientRect().toJSON() as DOMRect)

const copyKey = '<button type="button" class="kxed-action-icon kxed-button-subtle" data-kxed-copy-button aria-label="Copy">c</button>'
const aligned = [
  ['文本条目', `<div class="kxed-infolist-entry-value-row"><span id="v">localhost:18040</span>${copyKey}</div>`],
  ['单行代码条目', `<div class="kxed-infolist-code-box"><pre class="kxed-infolist-code"><code id="v">select 1</code></pre>${copyKey}</div>`],
] as const

for (const [name, value] of aligned) {
  it(`${name}的复制键与首行文字中线重合`, async () => {
    const body = `<dl class="kxed-infolist" style="width:420px"><div class="kxed-infolist-entry"><dt class="kxed-infolist-entry-label">值</dt><dd class="kxed-infolist-entry-value">${value}</dd></div></dl>`
    const opened = await openPage(browser, body, { head: `<style>${sheets.map(css).join('\n')}</style>`, viewport: { width: 600, height: 600 } })
    try {
      const { text, button } = await opened.page.evaluate(() => {
        // 不量文字矩形：它的高度按像素取整，1 倍屏上中线会偏半个多像素，超出容差。
        const line = window.defined(window.element('#v').parentElement, '值的外层')
        const { paddingTop, borderTopWidth, lineHeight } = getComputedStyle(line)
        const key = window.element('[data-kxed-copy-button]').getBoundingClientRect()
        return {
          text: line.getBoundingClientRect().top + Number.parseFloat(borderTopWidth) + Number.parseFloat(paddingTop) + Number.parseFloat(lineHeight) / 2,
          button: key.top + key.height / 2,
        }
      })
      expect(Math.abs(button - text), `复制键中线 ${button}，文字中线 ${text}`).toBeLessThanOrEqual(0.5)
    } finally {
      await opened.close()
    }
  })
}

it('代码条目的文字用主题等宽字体', async () => {
  const body = '<div class="kxed-infolist-code-box"><pre class="kxed-infolist-code"><code>select 1</code></pre></div>'
  const opened = await openPage(browser, body, { head: `<style>${sheets.map(css).join('\n')}</style>`, viewport: { width: 600, height: 600 } })
  try {
    const { code, themeFont } = await opened.page.evaluate(() => {
      return { code: getComputedStyle(window.element('.kxed-infolist-code > code')).fontFamily, themeFont: getComputedStyle(document.documentElement).getPropertyValue('--kxed-font-mono') }
    })
    expect(code).toBe(themeFont)
  } finally {
    await opened.close()
  }
})

it('长值条目的复制键紧跟在值后面，与值首行同排，不另起一行', async () => {
  const copy = '<button type="button" class="kxed-button kxed-action-icon kxed-button-subtle" data-kxed-copy-button aria-label="Copy">c</button>'
  const long = 'sig=' + 'abcdef0123456789'.repeat(12)
  const body = `<dl class="kxed-infolist" style="width:420px"><div class="kxed-infolist-entry" id="e"><dt class="kxed-infolist-entry-label">Sig</dt><dd class="kxed-infolist-entry-value"><span id="v">${long}</span>${copy}</dd></div></dl>`
  const opened = await openPage(browser, body, { head: `<style>${sheets.map(css).join('\n')}</style>`, viewport: { width: 600, height: 600 } })
  try {
    const value = await rect(opened.page, '#v')
    const button = await rect(opened.page, '[data-kxed-copy-button]')
    expect(button.top < value.top + 40, `复制键 top ${button.top} 落到了值首行之外（值 top ${value.top}）`).toBeTruthy()
    expect(button.left >= value.right - 1, `复制键应在值右侧：键 left ${button.left}，值 right ${value.right}`).toBeTruthy()
  } finally {
    await opened.close()
  }
})
