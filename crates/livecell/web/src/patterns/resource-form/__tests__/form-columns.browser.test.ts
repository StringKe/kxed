import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const STYLES = ['tokens.css', 'tokens-components.css', 'livecell.css', 'input.css', 'layout.css', 'field-shell.css', 'components.css', 'collection.css', 'layouts.css', 'tabs.css', 'surface.css', 'resource.css', 'admin.css']

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const field = (id: string, extra = '', style = '') => `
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

it('表单放得下时字段排两列，放不下时排一列', async () => {
  const opened = await openPage(browser, page, {
    runtime: false,
    viewport: { width: 1440, height: 900 },
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: STYLES.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n') } },
  })
  try {
    const read = (width: string, columns = '') =>
      opened.page.evaluate(
        ([width, columns]) => {
          const form = window.element('#form')
          form.style.width = width
          if (columns) form.style.setProperty('--kxed-form-cols', columns)
          else form.style.removeProperty('--kxed-form-cols')
          const box = (id: string) => window.element('#' + id).getBoundingClientRect()
          const side = (a: string, b: string) => Math.abs(box(a).top - box(b).top) < 1 && box(b).left > box(a).left
          return {
            pair: side('one', 'two'),
            repeater: side('qty', 'price'),
            longFull: box('long').width > box('one').width * 1.5,
            noteFull: box('note').width > box('cell').width * 1.5,
            half: box('half').width,
            one: box('one').width,
            hidden: window.element('#closed').checkVisibility(),
            gap: getComputedStyle(window.element('#compact')).rowGap,
            outside: side('loose', 'tail') || side('entry', 'next') || box('loose').width < box('outside').width - 1,
          }
        },
        [width, columns] as const,
      )
    for (const width of ['720px', '723.3px', '850.7px', '999.9px']) {
      const got = await read(width)
      expect(got.pair && got.repeater && got.longFull && got.noteFull, `${width}: ${JSON.stringify(got)}`).toBeTruthy()
      expect(Math.abs(got.half - got.one) < 1, `${width}: 只占一列的长字段应是半宽`).toBeTruthy()
      expect(got.hidden, '未选中的页签面板保持隐藏').toBe(false)
      expect(got.gap, '紧凑分区保持自己的间距').toBe('12px')
      expect(got.outside, '表单宿主之外的布局不受影响').toBe(false)
    }
    const narrow = await read('500px')
    expect(!narrow.pair && !narrow.repeater, JSON.stringify(narrow)).toBeTruthy()
    const single = await read('900px', '1')
    expect(!single.pair && !single.repeater, JSON.stringify(single)).toBeTruthy()
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
