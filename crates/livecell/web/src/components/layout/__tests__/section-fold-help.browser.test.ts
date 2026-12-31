import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const css = (...names: string[]) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const title = '<span class="kxed-section-heading"><h2 id="ID">自定义回传事件名</h2></span>'
const page = `
  <main class="kxed-fly" style="width: 40rem">
    <section class="kxed-section kxed-section-collapsible kxed-section-helped" data-kxed-surface="auto">
      <details class="kxed-section-fold">
        <summary class="kxed-section-header kxed-section-toggle">${title.replace('ID', 'real')}</summary>
        <div class="kxed-section-body">正文</div>
      </details>
      <div class="kxed-section-header kxed-section-fold-help">
        <div class="kxed-section-title">
          <span class="kxed-section-fold-ghost">${title.replace('ID', 'ghost')}</span>
          <span class="kxed-tooltip"><button type="button" class="kxed-field-tooltip">?</button></span>
        </div>
      </div>
    </section>
  </main>`

it('折叠分节的问号紧跟标题，点问号不开合，键盘分别聚焦', async () => {
  const opened = await openPage(browser, page, {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css">',
    files: {
      '/ux.css': {
        type: 'text/css',
        body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'field-shell.css', 'layouts.css', 'block.css'),
      },
    },
  })
  try {
    const open = () => opened.page.evaluate(() => window.element('details').hasAttribute('open'))
    const boxes = await opened.page.evaluate(() => {
      const box = (selector: string) => window.element(selector).getBoundingClientRect()
      const real = box('#real')
      const mark = box('button')
      return { gap: mark.left - real.right, offset: Math.abs(mark.top + mark.height / 2 - (real.top + real.height / 2)) }
    })
    expect(boxes.gap >= 0 && boxes.gap < 16, `问号应紧跟标题，间距 ${boxes.gap}`).toBeTruthy()
    expect(boxes.offset < 3, `问号应与标题同一行，偏差 ${boxes.offset}`).toBeTruthy()

    await opened.page.click('button')
    expect(await open()).toBe(false)
    await opened.page.click('#real')
    expect(await open()).toBe(true)

    await opened.page.focus('summary')
    await opened.page.keyboard.press('Tab')
    expect(await opened.page.evaluate(() => document.activeElement?.tagName)).toBe('BUTTON')
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}, 30_000)
