import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

const ASSETS = fileURLToPath(new URL('../../assets/', import.meta.url))
const css = (...names) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const field = (id) => `
  <div class="kxed-field"><label class="kxed-label" for="${id}">${id}</label>
    <div class="kxed-input-wrap"><input id="${id}" class="kxed-input"></div></div>`

const page = `
  <form class="kxed-resource-form" style="width: 40rem">
    ${field('bare')}
    <section class="kxed-section" data-kxed-surface="auto">
      <div class="kxed-section-header"><h2>Details</h2></div>
      <div class="kxed-section-body">${field('inside')}</div>
    </section>
    <div class="kxed-resource-form-actions"><button class="kxed-button" id="save">Save</button></div>
  </form>`

test('fields outside a Section line up with the fields inside it in a mixed form', async () => {
  const opened = await openPage(browser, page, {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css">',
    files: {
      '/ux.css': {
        type: 'text/css',
        body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'field-shell.css', 'components.css', 'layouts.css', 'surface.css', 'resource.css'),
      },
    },
  })
  try {
    const box = await opened.page.evaluate(() => {
      const rect = (id) => document.getElementById(id).getBoundingClientRect()
      return {
        bare: rect('bare'),
        inside: rect('inside'),
        section: document.querySelector('.kxed-section').getBoundingClientRect(),
        save: rect('save'),
      }
    })
    assert.ok(Math.abs(box.bare.left - box.inside.left) <= 1, `bare ${box.bare.left} vs inside ${box.inside.left}`)
    assert.ok(Math.abs(box.bare.right - box.inside.right) <= 1, `bare ${box.bare.right} vs inside ${box.inside.right}`)
    assert.ok(box.save.left <= box.section.left + 1, 'the action row keeps the form edge')
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
