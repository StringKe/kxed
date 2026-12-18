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
    const boxes = await opened.page.evaluate(() => {
      const rect = (id) => document.getElementById(id).getBoundingClientRect()
      const form = document.querySelector('form')
      return Array.from({ length: 12 }, (_, n) => {
        form.style.width = `${320 + 41 * n}px`
        form.dir = n % 2 ? 'ltr' : 'rtl'
        const edge = form.dir === 'ltr' ? 'left' : 'right'
        const section = document.querySelector('.kxed-section').getBoundingClientRect()
        return { bare: rect('bare'), inside: rect('inside'), inset: Math.abs(rect('save')[edge] - section[edge]) }
      })
    })
    for (const box of boxes) {
      assert.ok(Math.abs(box.bare.left - box.inside.left) <= 1, JSON.stringify(box))
      assert.ok(Math.abs(box.bare.right - box.inside.right) <= 1, JSON.stringify(box))
      assert.ok(box.inset <= 1, JSON.stringify(box))
    }
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})

test('top-level Tabs keep one frame and align mixed fields across widths and writing directions', async () => {
  const markup = `<div class="kxed-fly"><div class="kxed-resource-page-body">
    <form class="kxed-resource-form">
      ${field('bare')}
      <div class="kxed-tabs" data-kxed-surface="auto"><div class="kxed-tab-panel">${field('inside')}</div></div>
    </form></div></div>`
  const opened = await openPage(browser, markup, {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css">',
    files: {
      '/ux.css': {
        type: 'text/css',
        body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'field-shell.css', 'components.css', 'layouts.css', 'tabs.css', 'surface.css', 'resource.css', 'admin.css'),
      },
    },
  })
  try {
    const failures = []
    for (const width of [360, 640, 1024, 1440]) {
      await opened.page.setViewportSize({ width, height: 720 })
      const cases = await opened.page.evaluate(() => {
        const form = document.querySelector('form')
        const tabs = document.querySelector('.kxed-tabs')
        const input = (id) => document.getElementById(id).getBoundingClientRect()
        const border = (el) => parseFloat(getComputedStyle(el).borderLeftWidth)
        return ['auto', 'card', 'plain'].flatMap((surface) =>
          ['ltr', 'rtl'].map((dir) => {
            form.dir = dir
            tabs.dataset.kxedSurface = surface
            const bare = input('bare')
            const inside = input('inside')
            return {
              dir,
              surface,
              frame: border(form),
              edge: border(tabs),
              left: bare.left - inside.left,
              right: bare.right - inside.right,
              span: inside.width,
            }
          }),
        )
      })
      for (const row of cases) {
        const aligned = Math.abs(row.left) <= 1 && Math.abs(row.right) <= 1
        if (!aligned || !row.span || row.frame !== 0 || row.edge !== (row.surface === 'plain' ? 0 : 1)) failures.push({ width, ...row })
      }
    }
    assert.deepEqual(failures, [])
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
