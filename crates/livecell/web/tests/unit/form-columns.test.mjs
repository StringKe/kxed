import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

const ASSETS = fileURLToPath(new URL('../../../assets/', import.meta.url))
const STYLES = ['tokens.css', 'tokens-components.css', 'livecell.css', 'layout.css', 'field-shell.css', 'components.css', 'collection.css', 'layouts.css', 'tabs.css', 'surface.css', 'resource.css', 'admin.css']

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const field = (id, extra = '', style = '') => `
  <div class="kxed-field ${extra}" id="${id}" style="${style}"><label class="kxed-label" for="${id}-input">${id}</label>
    <div class="kxed-input-wrap"><input id="${id}-input" class="kxed-input"></div></div>`

const page = `
  <div class="kxed-resource-form" id="form">
    ${field('one')}${field('two')}
    ${field('long', 'kxed-field-wide')}
    ${field('half', '', '--kxed-span:1')}
    <section class="kxed-section kxed-section-compact" data-kxed-surface="auto">
      <div class="kxed-section-body" id="compact">${field('a')}${field('b')}</div>
    </section>
    <div class="kxed-tab-panel" id="closed" hidden>${field('secret')}</div>
    <div class="kxed-repeater-item"><div class="kxed-repeater-body">${field('qty')}${field('price')}</div></div>
    <div class="kxed-grid" style="--kxed-cols:2">${field('cell')}${field('note', 'kxed-field-wide')}</div>
  </div>
  <div id="outside" style="width: 60rem"><div class="kxed-section-body">${field('loose')}${field('tail', 'kxed-field-wide')}</div>
    <div class="kxed-infolist"><div class="kxed-infolist-entry" id="entry">a</div><div class="kxed-infolist-entry" id="next">b</div></div></div>`

test('forms lay fields out in two columns when they fit and one when they do not', async () => {
  const opened = await openPage(browser, page, {
    runtime: false,
    viewport: { width: 1440, height: 900 },
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: STYLES.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n') } },
  })
  try {
    const read = (width, columns = '') =>
      opened.page.evaluate(
        ([width, columns]) => {
          const form = document.getElementById('form')
          form.style.width = width
          if (columns) form.style.setProperty('--kxed-form-cols', columns)
          else form.style.removeProperty('--kxed-form-cols')
          const box = (id) => document.getElementById(id).getBoundingClientRect()
          const side = (a, b) => Math.abs(box(a).top - box(b).top) < 1 && box(b).left > box(a).left
          return {
            pair: side('one', 'two'),
            repeater: side('qty', 'price'),
            longFull: box('long').width > box('one').width * 1.5,
            noteFull: box('note').width > box('cell').width * 1.5,
            half: box('half').width,
            one: box('one').width,
            hidden: document.getElementById('closed').checkVisibility(),
            gap: getComputedStyle(document.getElementById('compact')).rowGap,
            outside: side('loose', 'tail') || side('entry', 'next') || box('loose').width < box('outside').width - 1,
          }
        },
        [width, columns],
      )
    for (const width of ['720px', '723.3px', '850.7px', '999.9px']) {
      const got = await read(width)
      assert.ok(got.pair && got.repeater && got.longFull && got.noteFull, `${width}: ${JSON.stringify(got)}`)
      assert.ok(Math.abs(got.half - got.one) < 1, `${width}: a long field spanning one column is a half`)
      assert.equal(got.hidden, false, 'an unselected tab panel stays hidden')
      assert.equal(got.gap, '12px', 'a compact section keeps its own gap')
      assert.equal(got.outside, false, 'nothing outside a form host changes')
    }
    const narrow = await read('500px')
    assert.ok(!narrow.pair && !narrow.repeater, JSON.stringify(narrow))
    const single = await read('900px', '1')
    assert.ok(!single.pair && !single.repeater, JSON.stringify(single))
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
