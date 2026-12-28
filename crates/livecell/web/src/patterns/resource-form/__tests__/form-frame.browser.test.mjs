import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const STYLES = ['tokens.css', 'tokens-components.css', 'livecell.css', 'layout.css', 'field-shell.css', 'components.css', 'layouts.css', 'tabs.css', 'surface.css', 'fly-enhancements.css', 'resource.css', 'admin.css']

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const field = '<div class="kxed-field"><label class="kxed-label">Name</label><div class="kxed-input-wrap"><input class="kxed-input"></div></div>'
const section = `<section class="kxed-section" data-kxed-surface="auto"><div class="kxed-section-body">${field}</div></section>`
const tabs = (inner) => `<div class="kxed-tabs" data-kxed-surface="auto"><div class="kxed-tab-panel">${inner}</div></div>`
const form = (id, inner) => `<form class="kxed-resource-form" id="${id}">${inner}<div class="kxed-resource-form-actions"><button class="kxed-button">Save</button></div></form>`

const page = `
  <div class="kxed-fly"><div class="kxed-resource-page-body">
    ${form('bare', field)}
    ${form('direct', field + section)}
    ${form('wrapped', `${field}<div class="kxed-grid">${section}</div>`)}
    ${form('tabbed', tabs('<div style="width:1200px">wide</div>'))}
    ${form('sections', section + section)}
    ${form('mixed', section + tabs(field) + section)}
    ${form('nested', `<section class="kxed-section" data-kxed-surface="auto"><div class="kxed-section-body">${tabs('<dl class="kxed-infolist" data-kxed-surface="auto"><dt>k</dt></dl>')}</div></section>`)}
  </div></div>`

test('only a form of bare fields gets its own frame, and top-level containers share spacing and a single surface', async () => {
  const opened = await openPage(browser, page, {
    runtime: false,
    viewport: { width: 1440, height: 900 },
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: STYLES.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n') } },
  })
  try {
    const read = () =>
      opened.page.evaluate(() => {
        const px = (el, name) => Number.parseFloat(getComputedStyle(el)[name])
        const forms = ['bare', 'direct', 'wrapped', 'tabbed'].map((id) => document.getElementById(id))
        const left = (selector) => document.querySelector(selector).getBoundingClientRect().left
        const gaps = (id) => Array.from(document.querySelectorAll(`#${id} > :is(.kxed-section, .kxed-tabs)`), (el) => px(el, 'marginTop')).slice(1)
        return {
          frame: forms.map((el) => px(el, 'borderTopWidth')),
          footLine: forms.map((el) => px(el.querySelector('.kxed-resource-form-actions'), 'borderTopWidth')),
          padding: forms.map((el) => px(el, 'paddingTop')),
          direct: left('#direct .kxed-section'),
          wrapped: left('#wrapped .kxed-section'),
          sections: gaps('sections'),
          mixed: gaps('mixed'),
          surfaces: Array.from(document.querySelectorAll('#nested [data-kxed-surface]'), (el) => px(el, 'borderTopWidth')),
          overflow: document.querySelector('#tabbed .kxed-tabs').getBoundingClientRect().width - document.getElementById('tabbed').getBoundingClientRect().width,
        }
      })
    const wide = await read()
    const dump = JSON.stringify(wide)
    assert.deepEqual(
      [wide.frame, wide.footLine],
      [
        [1, 0, 0, 0],
        [1, 0, 0, 0],
      ],
      dump,
    )
    assert.ok(Math.abs(wide.direct - wide.wrapped) < 0.5, `a layout wrapper keeps the section at full width: ${dump}`)
    assert.ok(wide.sections[0] > 0, dump)
    assert.deepEqual(wide.mixed, [wide.sections[0], wide.sections[0]], dump)
    assert.deepEqual(wide.surfaces, [1, 0, 0], dump)
    await opened.page.setViewportSize({ width: 390, height: 800 })
    const narrow = await read()
    assert.equal(narrow.padding[0], 16, JSON.stringify(narrow))
    assert.equal(narrow.padding[2], narrow.padding[1], JSON.stringify(narrow))
    assert.ok(narrow.overflow <= 0.5, `wide tab content does not widen the tabs: ${JSON.stringify(narrow)}`)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
