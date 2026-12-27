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

const control = (id) => `<div id="${id}-control" class="kxed-input-wrap"><input id="${id}" class="kxed-input"></div>`
const label = (id) => `<label id="${id}-label" class="kxed-label" for="${id}">${id}</label>`

const page = `
  <form style="width: 40rem">
    <div class="kxed-field">${label('plain')}${control('plain')}</div>
    <div class="kxed-field">${label('full')}<div id="full-helper" class="kxed-helper">Hint</div>${control('full')}<div id="full-error" class="kxed-error">Bad</div></div>
    <div class="kxed-field"><span id="titled-label" class="kxed-field-title"><label class="kxed-label" for="titled">titled</label><button type="button" class="kxed-field-tooltip">?</button></span>${control('titled')}</div>
    <div class="kxed-field"><div id="header-label" class="kxed-field-header"><label class="kxed-label" for="header">header</label><span class="kxed-hint">optional</span></div>${control('header')}</div>
    <div class="kxed-field"><span id="bar-label" class="kxed-label">bar</span>${control('bar')}</div>
    <div class="kxed-field kxed-field-inline kxed-toggle-field"><input id="inline" class="kxed-toggle" type="checkbox" role="switch">${label('inline')}</div>
  </form>`

test('a form label row sits flush on the next row and leaves the other field gaps alone', async () => {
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
    const gaps = await opened.page.evaluate(() => {
      const rect = (id) => document.getElementById(id).getBoundingClientRect()
      const between = (upper, lower) => rect(lower).top - rect(upper).bottom
      return {
        plain: between('plain-label', 'plain-control'),
        labelToHelper: between('full-label', 'full-helper'),
        helperToControl: between('full-helper', 'full-control'),
        controlToError: between('full-control', 'full-error'),
        titled: between('titled-label', 'titled-control'),
        header: between('header-label', 'header-control'),
        bar: between('bar-label', 'bar-control'),
        inlineMargin: getComputedStyle(document.getElementById('inline-label')).marginBlockEnd,
        titledText: rect('titled-label').bottom - document.querySelector('#titled-label > label').getBoundingClientRect().bottom,
        headerText: rect('header-label').bottom - document.querySelector('#header-label > label').getBoundingClientRect().bottom,
      }
    })
    const near = (actual, expected, name) => assert.ok(Math.abs(actual - expected) <= 0.5, `${name}: ${actual}, expected ${expected}; ${JSON.stringify(gaps)}`)
    for (const name of ['plain', 'labelToHelper', 'titled', 'header']) near(gaps[name], 0, name)
    for (const name of ['titledText', 'headerText']) near(gaps[name], 0, name)
    near(gaps.bar, 4, 'bar')
    near(gaps.helperToControl, 5, 'helperToControl')
    near(gaps.controlToError, 5, 'controlToError')
    assert.equal(gaps.inlineMargin, '0px')
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
