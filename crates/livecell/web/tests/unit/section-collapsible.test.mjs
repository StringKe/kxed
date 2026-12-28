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

test('an expanded collapsible section gives its body the full section width', async () => {
  const opened = await openPage(browser, page, {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css">',
    files: {
      '/ux.css': {
        type: 'text/css',
        body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'field-shell.css', 'components.css', 'layouts.css'),
      },
    },
  })
  try {
    for (const size of [640, 520, 850]) {
      const box = await opened.page.evaluate((size) => {
        document.querySelector('form').style.width = size + 'px'
        const width = (id) => document.getElementById(id).getBoundingClientRect().width
        const section = document.getElementById('advanced').getBoundingClientRect()
        const input = document.getElementById('limit').getBoundingClientRect()
        return { section: section.width, body: width('body'), input: input.width, inputRight: input.right, sectionRight: section.right }
      }, size)
      assert.ok(box.body >= box.section - 1, `body ${box.body} should span the section ${box.section}`)
      assert.ok(box.input > 200, `two-column inputs keep a usable width, got ${box.input}`)
      assert.ok(box.inputRight <= box.sectionRight + 1, 'fields stay inside the section')
    }
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
