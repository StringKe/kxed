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

const input = (id, label) => `
  <div id="${id}-field" class="kxed-field"><label class="kxed-label" for="${id}">${label}</label>
    <div class="kxed-input-wrap"><input id="${id}" class="kxed-input"></div></div>`
const toggle = (id, label, extra = '') => `
  <div id="${id}-field" class="kxed-field kxed-field-inline kxed-toggle-field">
    <input id="${id}" class="kxed-toggle" type="checkbox" role="switch"><label class="kxed-label" for="${id}">${label}</label>${extra}</div>`

const page = `
  <form style="width: 40rem">
    <div class="kxed-grid" style="--kxed-cols: 2">
      ${input('name', 'Name')}${toggle('export', 'Export cookies')}
      ${toggle('proxy', 'Force proxy', '<div class="kxed-helper">Hint</div>')}${input('team', 'Team')}
    </div>
  </form>`

test('a toggle beside a titled input shares its control row and keeps the field gap', async () => {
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
    const box = await opened.page.evaluate(() => {
      const rect = (id) => document.getElementById(id).getBoundingClientRect()
      const middle = (id) => rect(id).top + rect(id).height / 2
      return {
        inputMiddle: middle('name'),
        toggleMiddle: middle('export'),
        firstRowBottom: Math.max(rect('name-field').bottom, rect('export-field').bottom),
        secondRowTop: Math.min(rect('proxy-field').top, rect('team-field').top),
        gap: parseFloat(getComputedStyle(document.querySelector('.kxed-grid')).rowGap),
      }
    })
    assert.ok(Math.abs(box.inputMiddle - box.toggleMiddle) <= 1, `toggle middle ${box.toggleMiddle} vs input middle ${box.inputMiddle}`)
    assert.ok(box.secondRowTop - box.firstRowBottom <= box.gap + 1, `rows are ${box.secondRowTop - box.firstRowBottom} apart, grid gap is ${box.gap}`)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
