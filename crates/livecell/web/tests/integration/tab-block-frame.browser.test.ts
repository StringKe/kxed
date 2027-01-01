import { readFileSync } from 'node:fs'
import type { Browser, Page } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

// 与页面同序：核心样式在前，页签与资源页的样式按需加载、排在后面。
const STYLE = ['tokens', 'tokens-components', 'motion', 'livecell', 'input', 'field-shell', 'components', 'layouts', 'surface', 'buttons', 'button-variants', 'tag', 'tables', 'infolist', 'layout', 'table-tools', 'fly-table-ux', 'block', 'table', 'table-view', 'admin', 'tabs', 'resource']
  .map((name) => readFileSync(`${ASSETS}${name}.css`, 'utf8'))
  .join('\n')

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(body: string, run: (page: Page) => Promise<void>) {
  const opened = await openPage(browser, `<div class="kxed-fly"><div class="kxed-resource-page-body">${body}</div></div>`, { head: `<style>${STYLE}</style>`, viewport: { width: 1280, height: 1500 }, runtime: false })
  try {
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

const toggle = '<details class="kxed-table-column-toggle"><summary class="kxed-button kxed-table-columns-trigger" aria-label="Columns"><span class="kxed-button-section" aria-hidden="true"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor"><path d="M4 4h16v16H4z"/></svg></span></summary></details>'
const options = (extra = '') => `<div class="kxed-table-toolbar"><div class="kxed-table-toolbar-options">${extra}${toggle}</div></div>`
const search = '<div class="kxed-table-toolbar"><div class="kxed-table-toolbar-search"><span class="kxed-table-search-wrap"><input class="kxed-input kxed-table-search"></span></div></div>'
const child = (toolbar: string) => `<section class="kxed-resource-page"><div class="kxed-resource-page-body"><div class="kxed-table-wrap"><div class="kxed-table-block">${toolbar}
  <div class="kxed-table-panel"><div class="kxed-table-scroll"><table class="kxed-table" data-density="middle"><tbody><tr class="kxed-table-row"><td class="kxed-table-cell">A</td></tr></tbody></table></div></div>
</div></div></div></section>`
const single = (id: string, toolbar = '', title = 'Accounts') =>
  `<section class="kxed-embedded-relations kxed-view-relation-block" id="${id}"><h2 class="kxed-view-relation-heading"><span class="kxed-table-heading-icon" aria-hidden="true"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor"><path d="M4 4h16v16H4z"/></svg></span><span class="title">${title}</span><span class="kxed-badge" data-variant="light">0</span></h2>${child(toolbar)}</section>`
const strip = (names: string[]) => `<div class="kxed-tab-list" role="tablist">${names.map((name, index) => `<a class="kxed-tab" role="tab" aria-selected="${index === 0}"><span class="title">${name}</span></a>`).join('')}</div>`
const many = (id: string, toolbar = '', names = ['Accounts', 'History']) => `<div class="kxed-tabs kxed-embedded-relations kxed-view-relation-block" id="${id}">${strip(names)}<div class="kxed-tab-panel" role="tabpanel">${child(toolbar)}</div></div>`
const field = (id: string) => `<div class="kxed-field"><label class="kxed-label">Name</label><div class="kxed-input-wrap"><input class="kxed-input" id="${id}"></div></div>`
const section = (id: string, body: string) => `<section class="kxed-section" id="${id}" data-kxed-surface="auto"><div class="kxed-section-header"><h2 class="title">Details</h2></div><div class="kxed-section-body">${body}</div></section>`
const tabs = (id: string, body: string, look = '') => `<div class="kxed-tabs ${look}" id="${id}" data-kxed-surface="auto">${strip(['Basics', 'Tags'])}<div class="kxed-tab-panel" role="tabpanel">${body}</div></div>`
const form = (id: string, body: string) => `<form class="kxed-resource-form" id="${id}">${body}<div class="kxed-resource-form-actions"><button type="button" class="kxed-button">Save</button></div></form>`

const LONG = 'A relation name long enough to take more than half of the title band and wrap onto a second line inside its own half of the band without reaching the buttons'

it('关联子表有标题带：单张写标题，多张放页签，只有操作的工具条并进同一条', async () => {
  const cases = {
    'one-bare': single('one-bare'),
    'one-columns': single('one-columns', options()),
    'one-actions': single('one-actions', options('<button type="button" class="kxed-button">New</button>')),
    'one-search': single('one-search', search),
    'many-bare': many('many-bare'),
    'many-columns': many('many-columns', options()),
    'many-long': many(
      'many-long',
      options(),
      Array.from({ length: 14 }, (_, index) => `Relation ${index}`),
    ),
    'one-long': single('one-long', options(), LONG),
  }
  await within(Object.values(cases).join(''), async (page) => {
    const measured = await page.evaluate(
      (ids) =>
        Object.fromEntries(
          ids.map((id) => {
            const root = window.element(`#${id}`)
            const box = (selector: string) => window.element(selector, root).getBoundingClientRect()
            const outer = root.getBoundingClientRect()
            const panel = box('.kxed-table-panel')
            const button = root.querySelector('.kxed-table-toolbar-options')?.getBoundingClientRect()
            const summary = root.querySelector<HTMLElement>('.kxed-table-column-toggle > summary')
            const point = summary?.getBoundingClientRect()
            const gray = getComputedStyle(root).backgroundColor
            return [
              id,
              {
                band: Math.round(panel.top - outer.top),
                edges: [panel.left - outer.left, outer.right - panel.right, outer.bottom - panel.bottom].map(Math.round),
                title: Math.round(box('.title').left - outer.left),
                button: button && [Math.round((button.top + button.bottom) / 2 - outer.top), Math.round(outer.right - button.right)],
                hit: !point || summary?.contains(document.elementFromPoint(point.left + point.width / 2, point.top + point.height / 2)),
                // 滚出页签条的页签看不见，只算到页签条的末端。
                overlap:
                  button &&
                  Array.from(root.querySelectorAll('.title, .kxed-badge'), (el) => {
                    const { right, top, bottom } = el.getBoundingClientRect()
                    return { right: Math.min(right, el.closest('.kxed-tab-list')?.getBoundingClientRect().right ?? right), top, bottom }
                  }).some((rect) => rect.right > button.left && rect.bottom > button.top && rect.top < button.bottom),
                grays: [root, ...root.querySelectorAll('*')].filter((el) => getComputedStyle(el).backgroundColor === gray).length,
              },
            ]
          }),
        ),
      Object.keys(cases),
    )
    const shared = { edges: [4, 4, 4], hit: true, grays: 1 }
    const merged = { ...shared, band: 52, button: [26, 16], overlap: false }
    expect(measured).toMatchObject({
      'one-bare': { ...shared, band: 44 },
      'one-columns': { ...merged, title: 44 },
      'one-actions': { ...merged, title: 44 },
      'one-search': { ...shared, band: 96 },
      'many-bare': { ...shared, band: 44, title: 20 },
      'many-columns': { ...merged, title: 20 },
      'many-long': { ...merged, title: 20 },
      'one-long': { ...shared, overlap: false },
    })
  })
})

it('关联子表的副标题与标题、页签同列，是标题带下面的一行', async () => {
  const note = '<header class="kxed-resource-page-header"><div class="kxed-resource-page-headings"><p class="kxed-resource-page-subheading"><span class="note">Pick a role per app</span></p></div></header>'
  const noted = (html: string) => html.replace('<section class="kxed-resource-page">', `$&${note}`)
  const cases = { one: noted(single('one')), many: noted(many('many')), tools: noted(many('tools', options())) }
  await within(Object.values(cases).join(''), async (page) => {
    const measured = await page.evaluate(
      (ids) =>
        Object.fromEntries(
          ids.map((id) => {
            const root = window.element(`#${id}`)
            const outer = root.getBoundingClientRect()
            const box = (selector: string) => window.element(selector, root).getBoundingClientRect()
            const text = box('.kxed-resource-page-subheading')
            const next = (root.querySelector('.kxed-table-toolbar') ?? window.element('.kxed-table-panel', root)).getBoundingClientRect()
            return [id, { left: Math.round(box('.note').left - outer.left), above: Math.round(text.top - outer.top), below: Math.round(next.top - text.bottom) }]
          }),
        ),
      Object.keys(cases),
    )
    // 44 是标题带的高度，说明上下各留 8px。
    const row = { left: 20, above: 52, below: 8 }
    expect(measured).toStrictEqual({ one: row, many: row, tools: row })
  })
})

it('没有标题的表格把筛选页签放在标题带，位置与关联子表的页签一致，窄屏操作另起一行', async () => {
  const own = (id: string, extra = '', names = ['All', 'Pending']) =>
    `<div class="kxed-table-wrap" id="${id}"><div class="kxed-table-block"><div class="kxed-table-toolbar"><div class="kxed-table-toolbar-tabs">${strip(names)}</div>${extra}</div>
      <div class="kxed-table-panel"><div class="kxed-table-scroll"><table class="kxed-table" data-density="middle"><tbody><tr class="kxed-table-row"><td class="kxed-table-cell">A</td></tr></tbody></table></div></div></div></div>`
  const actions = '<div class="kxed-table-toolbar-options"><button type="button" class="kxed-button" data-variant="default">Export</button><button type="button" class="kxed-button">New</button></div>'
  const names = Array.from({ length: 14 }, (_, index) => `Status ${index}`)
  const cases = { bare: own('bare'), actions: own('actions', actions), long: own('long', actions, names) }
  await within(Object.values(cases).join(''), async (page) => {
    const read = () =>
      page.evaluate(
        (ids) =>
          Object.fromEntries(
            ids.map((id) => {
              const root = window.element(`#${id} > .kxed-table-block`)
              const outer = root.getBoundingClientRect()
              const box = (selector: string) => window.element(selector, root).getBoundingClientRect()
              const [panel, list] = [box('.kxed-table-panel'), box('.kxed-tab-list')]
              const button = root.querySelector('.kxed-table-toolbar-options > :last-child')?.getBoundingClientRect()
              return [
                id,
                {
                  band: Math.round(panel.top - outer.top),
                  title: Math.round(box('.title').left - outer.left),
                  line: Math.round(panel.top - list.bottom),
                  button: button && Math.round(outer.right - button.right),
                  below: button && button.top >= list.bottom,
                  overflow: document.documentElement.scrollWidth - innerWidth,
                },
              ]
            }),
          ),
        Object.keys(cases),
      )
    const beside = { band: 52, title: 20, line: 0, button: 16, below: false, overflow: 0 }
    expect(await read()).toMatchObject({ bare: { band: 44, title: 20, line: 0 }, actions: beside, long: beside })
    await page.setViewportSize({ width: 390, height: 1500 })
    const stacked = { title: 20, below: true, overflow: 0 }
    expect(await read()).toMatchObject({ bare: { band: 44, title: 20, line: 0 }, actions: stacked, long: stacked })
  })
})

it('页签表单与分节表单是同一种灰底容器，页签排在标题带，嵌套、弹窗与分步表单里不画', async () => {
  const plain = {
    nested: section('outer', tabs('nested', field('n'))),
    modal: `<div class="kxed-modal-body">${tabs('modal', field('m'))}</div>`,
    drawer: `<div class="kxed-drawer-body">${tabs('drawer', field('d'))}</div>`,
    wizard: `<form class="kxed-resource-form"><div class="kxed-wizard">${tabs('wizard', field('w'))}</div></form>`,
  }
  const body = form('sections', section('details', field('in-section'))) + form('tabbed', tabs('tabs', field('in-tabs') + section('inner', field('x')))) + tabs('contained', 'text', 'kxed-tabs-contained') + Object.values(plain).join('')
  await within(body, async (page) => {
    for (const theme of ['light', 'dark']) {
      const read = (id: string, band: string, panel: string, input: string, save: string) =>
        page.evaluate(
          ({ id, band, panel, input, save }) => {
            const root = window.element(`#${id}`)
            const outer = root.getBoundingClientRect()
            const white = window.element(panel, root)
            const box = white.getBoundingClientRect()
            const style = getComputedStyle(white)
            return {
              gray: getComputedStyle(root).backgroundColor,
              frame: [getComputedStyle(root).borderTopWidth, getComputedStyle(root).borderTopLeftRadius],
              band: [box.top - outer.top, window.element(band, root).getBoundingClientRect().bottom - box.top].map(Math.round),
              title: Math.round(window.element('.title', root).getBoundingClientRect().left - outer.left),
              edges: [box.left - outer.left, outer.right - box.right, outer.bottom - box.bottom].map(Math.round),
              panel: [style.backgroundColor, style.borderTopWidth, style.borderTopLeftRadius, style.padding],
              field: Math.round(window.element(input).getBoundingClientRect().left - outer.left),
              save: Math.round(outer.right - window.element(save).getBoundingClientRect().right),
            }
          },
          { id, band, panel, input, save },
        )
      await page.evaluate((theme) => {
        document.documentElement.dataset.kxedTheme = theme
      }, theme)
      const tabbed = await read('tabs', '.kxed-tab-list', '.kxed-tab-panel', '.kxed-input-wrap:has(#in-tabs)', '#tabbed .kxed-resource-form-actions button')
      expect(tabbed, theme).toStrictEqual(await read('details', '.kxed-section-header', '.kxed-section-body', '.kxed-input-wrap:has(#in-section)', '#sections .kxed-resource-form-actions button'))
      expect(tabbed).toMatchObject({ band: [44, 0], edges: [4, 4, 4], title: 20, field: 25, save: 25 })
    }
    const paint = await page.evaluate(
      (ids) => {
        const gray = getComputedStyle(window.element('#tabbed')).backgroundColor
        return ids.filter((id) => getComputedStyle(window.element(`#${id}`)).backgroundColor === gray)
      },
      ['sections', 'details', 'tabbed', 'tabs', 'inner', 'contained', ...Object.keys(plain)],
    )
    expect(paint).toStrictEqual(['sections', 'tabbed', 'contained'])
  })
})

it('只有一个标题区块的整页表单是一块灰底容器，底栏是最下面的一条，没有底栏时只留灰边；两个及以上时每块各自成块', async () => {
  const bare = (id: string, body: string) => `<form class="kxed-resource-form" id="${id}">${body}</form>`
  const folded = (id: string, open = '') => `<details class="kxed-section kxed-section-collapsible" id="${id}" data-kxed-surface="auto" ${open}><summary class="kxed-section-header kxed-section-toggle"><span class="title">More</span></summary><div class="kxed-section-body">${field(`${id}-field`)}</div></details>`
  const off = `<section class="kxed-section" data-kxed-surface="auto"><div class="kxed-section-header"><h2>Off</h2></div><div class="kxed-section-body" style="display:none">x</div></section>`
  const fieldset = `<fieldset class="kxed-fieldset" data-kxed-surface="auto"><legend>Group</legend><div class="kxed-fieldset-body">${field('in-fieldset')}</div></fieldset>`
  const alert = '<div class="kxed-alert" id="alert">Failed</div>'
  const forms = {
    one: form('one', section('one-a', field('f1'))),
    two: `<form class="kxed-resource-form" id="two" data-kxed-blocks="">${section('two-a', field('f2'))}${section('two-b', field('f3'))}<div class="kxed-resource-form-footer"><div class="kxed-resource-form-actions"><button type="button" class="kxed-button">Save</button></div></div></form>`,
    tabbed: form('tabbed', tabs('tabbed-a', field('f4'))),
    fields: form('fields', field('f5')),
    group: form('group', fieldset),
    closed: form('closed', field('f6') + folded('closed-b')),
    off: form('off', field('f7') + off),
    mixed: form('mixed', field('f8') + section('mixed-a', field('f9'))),
    failed: form('failed', section('failed-a', field('f10')) + alert),
    listed: form('listed', field('f11') + child('')),
    read: bare('read', section('read-a', 'text')),
    'read-tabs': bare('read-tabs', tabs('read-tabs-a', 'text')),
    'read-fields': bare('read-fields', field('f12')),
  }
  const inside = `<div class="kxed-modal-body">${form('in-modal', section('modal-a', field('f13')))}</div><div class="kxed-drawer-body">${form('in-drawer', field('f14'))}</div>`
  await within(Object.values(forms).join('') + inside, async (page) => {
    for (const theme of ['light', 'dark']) {
      const got = await page.evaluate(
        ({ ids, theme }) => {
          document.documentElement.dataset.kxedTheme = theme
          const probe = document.createElement('i')
          probe.style.background = 'var(--kxed-block-bg)'
          document.body.append(probe)
          const gray = getComputedStyle(probe).backgroundColor
          probe.remove()
          const paints = (el: Element) => getComputedStyle(el).backgroundColor === gray
          return Object.fromEntries(
            ids.map((id) => {
              const root = window.element(`#${id}`)
              const outer = root.getBoundingClientRect()
              const bar = root.querySelector('.kxed-resource-form-actions')
              const save = bar?.querySelector('button')?.getBoundingClientRect()
              const input = root.querySelector('.kxed-input-wrap')?.getBoundingClientRect()
              // 裸字段表单的灰底是描边与底栏，不是背景色。
              const nested = Array.from(root.querySelectorAll('*')).filter((el) => el !== bar && paints(el)).length
              const last = Array.from(root.querySelectorAll('.kxed-section-body, .kxed-fieldset-body, .kxed-tab-panel, .kxed-alert')).findLast((el) => el.getBoundingClientRect().height > 0)
              return [
                id,
                {
                  gray: paints(root) || getComputedStyle(root).borderBottomColor === gray,
                  radius: getComputedStyle(root).borderBottomLeftRadius,
                  nested,
                  line: bar && getComputedStyle(bar).borderTopWidth,
                  save: save && Math.round(outer.right - save.right),
                  // 按钮离右边与字段离左边一样远。
                  aligned: !save || !input || Math.abs(outer.right - save.right - (input.left - outer.left)) < 0.5,
                  // 按钮中线到容器底边是底栏高度的一半。
                  middle: save && Math.round(outer.bottom - (save.top + save.bottom) / 2),
                  below: last && Math.round(outer.bottom - last.getBoundingClientRect().bottom),
                },
              ]
            }),
          )
        },
        { ids: [...Object.keys(forms), 'in-modal', 'in-drawer'], theme },
      )
      const frame = { gray: true, radius: '12px', nested: 0 }
      const bar = { ...frame, line: '0px', save: 25, aligned: true, middle: 26 }
      expect(got, theme).toMatchObject({
        one: { ...bar, below: 56 },
        two: { gray: false, nested: 3, line: '0px', save: 25, middle: 26, below: 56 },
        tabbed: { ...bar, below: 56 },
        fields: bar,
        group: { ...bar, below: 56 },
        closed: bar,
        off: bar,
        mixed: { ...bar, below: 56 },
        failed: { ...bar, below: 56 },
        listed: bar,
        read: { ...frame, below: 4 },
        'read-tabs': { ...frame, below: 4 },
        'read-fields': frame,
        'in-modal': { gray: false, nested: 0 },
        'in-drawer': { gray: false, nested: 0 },
      })
    }
    const gaps = await page.evaluate(() => {
      const box = (selector: string) => window.element(selector).getBoundingClientRect()
      return {
        between: Math.round(box('#two-b').top - box('#two-a').bottom),
        closed: Math.round(box('#closed .kxed-resource-form-actions').top - box('#closed-b').bottom),
        top: Math.round(box('#mixed .kxed-label').top - box('#mixed').top),
      }
    })
    expect(gaps).toStrictEqual({ between: 16, closed: 0, top: 20 })
  })
})
