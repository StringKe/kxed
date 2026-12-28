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

const field = (style) => `
  <div class="kxed-field" style="width: 20rem">
    <div class="kxed-input-wrap">
      <textarea id="bio" class="kxed-textarea kxed-textarea-autosize" rows="1"${style ? ` style="${style}"` : ''}></textarea>
    </div>
  </div>`

async function within(style, run) {
  const opened = await openPage(browser, field(style), {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'field-shell.css', 'components.css') } },
  })
  try {
    await run(opened.page)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
}

const measure = (page) =>
  page.evaluate(() => {
    const area = document.getElementById('bio')
    return { height: area.getBoundingClientRect().height, line: parseFloat(getComputedStyle(area).lineHeight), scrolls: area.scrollHeight > area.clientHeight + 1 }
  })

test('autosize grows with each line between its row limits and scrolls past the upper one', async () => {
  await within('--kxed-textarea-min-rows: 2; --kxed-textarea-max-rows: 4', async (page) => {
    const empty = await measure(page)
    await page.fill('#bio', 'a\nb\nc')
    const three = await measure(page)
    assert.ok(Math.abs(three.height - empty.height - three.line) < 1, `two lines hold the minimum, the third adds one line: ${JSON.stringify({ empty, three })}`)
    await page.fill('#bio', 'a\nb\nc\nd\ne\nf\ng')
    const many = await measure(page)
    assert.ok(Math.abs(many.height - three.height - many.line) < 1, `growth stops at four lines: ${JSON.stringify({ three, many })}`)
    assert.equal(many.scrolls, true)
  })
})

test('autosize without limits starts at one control height and keeps growing', async () => {
  await within('', async (page) => {
    const empty = await measure(page)
    assert.equal(Math.round(empty.height), 34, 'one sm control height inside the 1px wrap border')
    await page.fill('#bio', Array.from({ length: 12 }, (_, i) => `line ${i}`).join('\n'))
    const grown = await measure(page)
    assert.equal(grown.scrolls, false)
    assert.ok(grown.height > empty.height + 10 * grown.line, JSON.stringify({ empty, grown }))
  })
})
