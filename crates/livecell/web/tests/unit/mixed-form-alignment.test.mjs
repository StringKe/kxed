import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { showRouteSkeleton } from '../../src/dom/route-skeleton.ts'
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
    <div class="kxed-collapse" data-kxed-surface="auto"><div class="kxed-collapse-item"><details class="kxed-collapse-panel" open><summary class="kxed-collapse-header">more</summary><div class="kxed-collapse-body">${field('panel')}</div></details></div></div>
    <div class="kxed-stack"><div class="kxed-collapse" data-kxed-surface="filled"><div class="kxed-collapse-item"><details class="kxed-collapse-panel" open><summary class="kxed-collapse-header">more</summary><div class="kxed-collapse-body">${field('stacked')}</div></details></div></div></div>
    <div class="kxed-collapse" data-kxed-surface="plain"><div class="kxed-collapse-item"><details class="kxed-collapse-panel" open><summary class="kxed-collapse-header">more</summary><div class="kxed-collapse-body">${field('unframed')}</div></details></div></div>
    <div class="kxed-collapse" data-kxed-surface="separated"><div class="kxed-collapse-item" data-kxed-surface="filled"><details class="kxed-collapse-panel" open><summary class="kxed-collapse-header">more</summary><div class="kxed-collapse-body">${field('blocks')}</div></details></div></div>
    <div class="kxed-card" data-kxed-surface="plain">card</div>
    <dl class="kxed-infolist" data-kxed-surface="plain"><dt>k</dt></dl>
    <div class="kxed-stack"><div class="kxed-card" data-kxed-surface="plain">card</div></div>
    <div class="kxed-resource-form-actions"><button class="kxed-button" id="save">Save</button></div>
  </form>`

// 服务端对每种表单形状的真实输出：进入该页的链接上的占位声明与整块内容区，由 src/fly/resource/tests/form_shapes.rs 生成并守住。
const PAGES = JSON.parse(readFileSync(new URL('./fixtures/form-pages.json', import.meta.url), 'utf8'))
// 首个字段不在表单的缩进列上，底栏不跟它对齐：浅底分节与带框折叠面板自带内边距而表单不缩进，退回原宽的栅格排在缩进列外面。
const BOXED_FIRST_FIELD = new Set(['section-filled', 'collapse', 'grid-repeater-panels-then-section'].map((name) => `/admin/${name}/create`))
// 前面一段与服务端 `core_styles` 同名同序：同特异度时后加载的胜出，缺一份就测不出占位样式被顶掉。
const BASE = [
  'tokens',
  'tokens-components',
  'motion',
  'route-skeleton',
  'route-skeleton-form',
  'livecell',
  'field-shell',
  'components',
  'surface',
  'buttons',
  'button-loading',
  'collections',
  'tables',
  'infolist',
  'widget',
  'uploads',
  'actions',
  'notification',
  'color',
  'layout',
  'slots',
  'table-tools',
  'fly-table-ux',
  'fly-enhancements',
  'fly-polish',
  'admin',
  'resource',
].map((name) => `${name}.css`)
const PANEL = ['panel.css', 'panel-layouts.css']

const openMain = (...sheets) =>
  openPage(browser, '<div class="kxed-fly"><div class="kxed-panel"><main></main></div></div>', {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: css(...sheets) } },
  })

// 首个有标签的字段（折叠面板的占位把标题行也画成字段，标题行不带标签）与底栏第一个按钮的左缘。分步表单的底栏第一个按钮是向导自己的「下一步」。
const firstField = (page, markup) =>
  page.evaluate((html) => {
    document.querySelector('main').outerHTML = html
    const { x, y, width } = document.querySelector('main .kxed-field:has(> :is(.kxed-label, .kxed-sk-caption))').getBoundingClientRect()
    const foot = document.querySelector('main :is(.kxed-wizard-actions, .kxed-resource-form-actions) > :is(.kxed-button, .kxed-sk-button)').getBoundingClientRect().x
    return { x, y, width, foot }
  }, markup)

test('the route skeleton puts the first field where every form shape will put it', async () => {
  let drawn
  globalThis.document = { createElement: () => (drawn = { setAttribute() {}, remove() {} }) }
  const skeletons = PAGES.map(({ main, skeleton }) => {
    showRouteSkeleton({ querySelector: () => null, appendChild() {} }, skeleton)
    const [open] = /^<main[^>]*>/.exec(main)
    return `${open}<div class="kxed-route-skeleton">${drawn.innerHTML}</div></main>`
  })
  delete globalThis.document
  // 占位在来源页上画：首次进入时那里没有目标表单的容器样式，进过一次之后样式留在 head 里，两种都要对齐。
  const source = await openMain(...BASE, ...PANEL)
  const target = await openMain(...BASE, 'layouts.css', 'tabs.css', 'wizard.css', 'collapse.css', ...PANEL)
  try {
    const moved = []
    for (const width of [390, 1440]) {
      for (const { page } of [source, target]) await page.setViewportSize({ width, height: 900 })
      for (const [index, { path, main }] of PAGES.entries()) {
        // 夹具不接 runtime，不让 Alpine 求值；本该由它摘掉的首个页签面板的 x-cloak 手动去掉。
        const expected = await firstField(target.page, main.replace('<main', '<main x-ignore').replace(' x-cloak=""', ''))
        if (!BOXED_FIRST_FIELD.has(path) && Math.abs(expected.foot - expected.x) > 1) moved.push({ path, width, keys: ['actions'], expected })
        for (const [from, { page }] of Object.entries({ source, revisit: target })) {
          const got = await firstField(page, skeletons[index])
          const keys = ['x', 'y', 'width', 'foot'].filter((key) => Math.abs(expected[key] - got[key]) > 1)
          if (keys.length > 0) moved.push({ path, width, from, keys, expected, got })
        }
      }
    }
    assert.deepEqual(moved, [])
    assert.deepEqual([...(await source.failures()), ...(await target.failures())], [])
  } finally {
    await source.close()
    await target.close()
  }
})

test('fields outside a Section line up with the fields inside it in a mixed form', async () => {
  const opened = await openPage(browser, page, {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css">',
    files: {
      '/ux.css': {
        type: 'text/css',
        body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'layout.css', 'field-shell.css', 'components.css', 'layouts.css', 'collapse.css', 'surface.css', 'resource.css'),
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
        const collapse = document.querySelector('.kxed-collapse').getBoundingClientRect()
        // 无框折叠面板自己向外扩，只比里面的字段。
        const plain = Array.from(document.querySelectorAll('[data-kxed-surface="plain"]:not(.kxed-collapse)'), (el) => Math.abs(el.getBoundingClientRect()[edge] - rect('bare')[edge]))
        const panels = ['panel', 'stacked', 'unframed', 'blocks'].flatMap((id) => [rect(id).left - rect('bare').left, rect(id).right - rect('bare').right])
        return { panels, bare: rect('bare'), inside: rect('inside'), inset: Math.abs(rect('save')[edge] - rect('bare')[edge]), collapse: Math.abs(collapse.left - section.left) + Math.abs(collapse.right - section.right), plain }
      })
    })
    for (const box of boxes) {
      assert.ok(box.collapse <= 1, JSON.stringify(box))
      assert.ok(
        box.panels.every((delta) => Math.abs(delta) < 0.5),
        JSON.stringify(box),
      )
      assert.ok(Math.max(...box.plain) <= 1, JSON.stringify(box))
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
        body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'layout.css', 'field-shell.css', 'components.css', 'layouts.css', 'tabs.css', 'surface.css', 'resource.css', 'admin.css'),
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
