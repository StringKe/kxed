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
  <form class="kxed-account-form" style="width: 30rem">
    <h2 id="form-title">Password</h2>
    <div class="kxed-field" id="form-body"><input class="kxed-input"></div>
  </form>
  <section class="kxed-account-group" style="width: 30rem">
    <h2 class="kxed-account-group-title" id="group-title">Sign-in identifiers</h2>
    <dl class="kxed-infolist kxed-account-identifiers" id="group-body">
      <dt class="kxed-infolist-label">Username</dt><dd class="kxed-infolist-value">ada</dd>
    </dl>
  </section>`

test('a read-only account group spaces its title from the list like a form group does', async () => {
  const opened = await openPage(browser, page, {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css">',
    files: {
      '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'components.css', 'infolist.css', 'account-form.css') },
    },
  })
  try {
    for (const width of [480, 240, 140]) {
      const box = await opened.page.evaluate((width) => {
        for (const root of document.querySelectorAll('.kxed-account-form,.kxed-account-group')) root.style.width = width + 'px'
        const gap = (title, body) => document.getElementById(body).getBoundingClientRect().top - document.getElementById(title).getBoundingClientRect().bottom
        const font = (id) => getComputedStyle(document.getElementById(id)).fontSize
        return {
          form: gap('form-title', 'form-body'),
          group: gap('group-title', 'group-body'),
          formFont: font('form-title'),
          groupFont: font('group-title'),
        }
      }, width)
      assert.ok(box.group > 0, `title touches the list: ${box.group}`)
      assert.ok(Math.abs(box.group - box.form) <= 1, `group gap ${box.group} vs form gap ${box.form}`)
      assert.equal(box.groupFont, box.formFont)
    }
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
