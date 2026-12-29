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

const page = `
  <form style="width: 40rem">
    <details id="advanced" class="kxed-section kxed-section-collapsible" open>
      <summary class="kxed-section-header kxed-section-toggle"><h2>Advanced</h2></summary>
      <div id="body" class="kxed-section-body">
        <div class="kxed-grid" style="--kxed-cols: 2">
          <div class="kxed-field"><label class="kxed-label" for="limit">Rate limit</label>
            <div class="kxed-input-wrap"><input id="limit" class="kxed-input"></div></div>
          <div class="kxed-field"><label class="kxed-label" for="payload">Payload</label>
            <div class="kxed-input-wrap"><textarea id="payload" class="kxed-textarea"></textarea></div></div>
        </div>
      </div>
    </details>
  </form>`

it('折叠分节展开时，正文占满分节宽度', async () => {
  const opened = await openPage(browser, page, {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css">',
    files: {
      '/ux.css': {
        type: 'text/css',
        body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'input.css', 'field-shell.css', 'components.css', 'layouts.css'),
      },
    },
  })
  try {
    for (const size of [640, 520, 850]) {
      const box = await opened.page.evaluate((size) => {
        window.element('form').style.width = size + 'px'
        const width = (id: string) => window.element(`#${id}`).getBoundingClientRect().width
        const section = window.element('#advanced').getBoundingClientRect()
        const input = window.element('#limit').getBoundingClientRect()
        return { section: section.width, body: width('body'), input: input.width, inputRight: input.right, sectionRight: section.right }
      }, size)
      expect(box.body >= box.section - 1, `正文 ${box.body} 应占满分节 ${box.section}`).toBeTruthy()
      expect(box.input > 200, `两列输入框保持可用宽度，实际 ${box.input}`).toBeTruthy()
      expect(box.inputRight <= box.sectionRight + 1, '字段不超出分节').toBeTruthy()
    }
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
