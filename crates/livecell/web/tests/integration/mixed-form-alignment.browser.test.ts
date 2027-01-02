import { readFileSync } from 'node:fs'
import type { Browser, Page } from 'playwright-core'
import { defined } from '#tests/defined'
import { fake } from '#tests/fake'
import { ASSETS, WEB } from '#tests/paths'
import { afterAll, beforeAll, expect, it, vi } from 'vite-plus/test'
import { showRouteSkeleton } from '#runtime/ui/route-skeleton'
import { launchBrowser, openPage } from '#tests/real-browser'

const css = (...names: string[]) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const field = (id: string) => `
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
    <div class="kxed-collapse" data-kxed-surface="separated"><div class="kxed-collapse-item"><details class="kxed-collapse-panel" open><summary class="kxed-collapse-header">more</summary><div class="kxed-collapse-body">${field('blocks')}</div></details></div></div>
    <div class="kxed-card" data-kxed-surface="plain">card</div>
    <dl class="kxed-infolist" data-kxed-surface="plain"><dt>k</dt></dl>
    <div class="kxed-stack"><div class="kxed-card" data-kxed-surface="plain">card</div></div>
    <div class="kxed-resource-form-actions"><button class="kxed-button" id="save">Save</button></div>
  </form>`

// 服务端对每种表单形状的真实输出：进入该页的链接上的占位声明与整块内容区，由 src/fly/resource/tests/form_shapes.rs 生成并守住。
const PAGES: { path: string; main: string; skeleton: string }[] = JSON.parse(readFileSync(WEB + 'tests/fixtures/form-pages.json', 'utf8'))
// 首个字段不在表单的缩进列上，底栏不跟它对齐：浅底分节与带框折叠面板自带内边距而表单不缩进，退回原宽的栅格排在缩进列外面。
// 拆成几块的表单，底栏对齐的是区块的边，不是块内的字段。
const BOXED_FIRST_FIELD = new Set(['section-filled', 'collapse', 'grid-repeater-panels-then-section', 'sections'].map((name) => `/admin/${name}/create`))
// 前面一段与服务端 `core_styles` 同名同序：同特异度时后加载的胜出，缺一份就测不出占位样式被顶掉。
const BASE = [
  'tokens',
  'tokens-components',
  'motion',
  'route-skeleton',
  'route-skeleton-form',
  'livecell',
  'input',
  'field-shell',
  'components',
  'tag',
  'layouts',
  'surface',
  'buttons',
  'button-loading',
  'collections',
  'tables',
  'infolist',
  'widget',
  'actions',
  'notification',
  'color',
  'button-variants',
  'layout',
  'slots',
  'table-tools',
  'fly-table-ux',
  'block',
  'table',
  'stat',
  'admin',
  'resource',
].map((name) => `${name}.css`)
const PANEL = ['panel.css', 'panel-layouts.css']

const openMain = (...sheets: string[]) =>
  openPage(browser, '<div class="kxed-fly"><div class="kxed-panel"><main></main></div></div>', {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: css(...sheets) } },
  })

// 首个有标签的字段（折叠面板的占位把标题行也画成字段，标题行不带标签）的左缘，与底栏离表单边的距离。底栏靠右，把最后一个按钮的右缘按表单中线镜像到左边来比；分步表单的底栏靠左，取第一个按钮，也就是向导自己的「下一步」。
const firstField = (page: Page, markup: string) =>
  page.evaluate((html) => {
    window.element('main').outerHTML = html
    const { x, y, width } = window.element('main .kxed-field:has(> :is(.kxed-label, .kxed-sk-caption))').getBoundingClientRect()
    const buttons = Array.from(document.querySelectorAll('main :is(.kxed-wizard-actions, .kxed-resource-form-actions) > :is(.kxed-button, .kxed-sk-button)'), (el) => el.getBoundingClientRect())
    const form = window.element('main .kxed-resource-form').getBoundingClientRect()
    const foot = document.querySelector('main .kxed-wizard-list') ? buttons[0].x : form.left + form.right - (buttons.at(-1)?.right ?? 0)
    return { x, y, width, foot }
  }, markup)

it('路由占位把首个字段画在各种表单形状实际落点的位置', async () => {
  let drawn: { innerHTML: string; setAttribute(): void; remove(): void } | undefined
  vi.stubGlobal('document', { createElement: () => (drawn = { innerHTML: '', setAttribute() {}, remove() {} }) })
  const skeletons = PAGES.map(({ main, skeleton }) => {
    showRouteSkeleton(fake<HTMLElement>({ querySelector: () => null, appendChild() {} }), skeleton)
    const [open] = defined(/^<main[^>]*>/.exec(main), 'main 开始标签')
    return `${open}<div class="kxed-route-skeleton">${defined(drawn, '占位节点').innerHTML}</div></main>`
  })
  Reflect.deleteProperty(globalThis, 'document')
  // 占位在来源页上画：首次进入时那里没有目标表单的容器样式，进过一次之后样式留在 head 里，两种都要对齐。
  const source = await openMain(...BASE, ...PANEL)
  const target = await openMain(...BASE, 'tabs.css', 'wizard.css', 'collapse.css', ...PANEL)
  try {
    const moved: object[] = []
    for (const width of [390, 1440]) {
      for (const { page } of [source, target]) await page.setViewportSize({ width, height: 900 })
      for (const [index, { path, main }] of PAGES.entries()) {
        // 夹具不接 runtime，不让 Alpine 求值；本该由它摘掉的首个页签面板的 x-cloak 手动去掉。页头菜单等浮层的 x-cloak 留着，否则面板会摊开把页面撑高。
        const expected = await firstField(target.page, main.replace('<main', '<main x-ignore').replace(/(<[^>]*class="kxed-tab-panel"[^>]*?) x-cloak=""/, '$1'))
        if (!BOXED_FIRST_FIELD.has(path) && Math.abs(expected.foot - expected.x) > 1) moved.push({ path, width, keys: ['actions'], expected })
        for (const [from, { page }] of Object.entries({ source, revisit: target })) {
          const got = await firstField(page, skeletons[index])
          const keys = (['x', 'y', 'width', 'foot'] as const).filter((key) => Math.abs(expected[key] - got[key]) > 1)
          if (keys.length > 0) moved.push({ path, width, from, keys, expected, got })
        }
      }
    }
    expect(moved).toStrictEqual([])
    expect([...(await source.failures()), ...(await target.failures())]).toStrictEqual([])
  } finally {
    await source.close()
    await target.close()
  }
})

it('混合表单里 Section 外的字段与 Section 内的字段对齐', async () => {
  const opened = await openPage(browser, page, {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css">',
    files: {
      '/ux.css': {
        type: 'text/css',
        body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'input.css', 'layout.css', 'field-shell.css', 'components.css', 'layouts.css', 'collapse.css', 'surface.css', 'resource.css'),
      },
    },
  })
  try {
    const boxes = await opened.page.evaluate(() => {
      const rect = (id: string) => window.element(`#${id}`).getBoundingClientRect()
      const form = window.element('form')
      return Array.from({ length: 12 }, (_, n) => {
        form.style.width = `${320 + 41 * n}px`
        form.dir = n % 2 ? 'ltr' : 'rtl'
        const [edge, end] = form.dir === 'ltr' ? (['left', 'right'] as const) : (['right', 'left'] as const)
        const section = window.element('.kxed-section').getBoundingClientRect()
        const collapse = window.element('.kxed-collapse').getBoundingClientRect()
        // 无框折叠面板自己向外扩，只比里面的字段。
        const plain = Array.from(document.querySelectorAll('[data-kxed-surface="plain"]:not(.kxed-collapse)'), (el) => Math.abs(el.getBoundingClientRect()[edge] - rect('bare')[edge]))
        const panels = ['panel', 'stacked', 'unframed', 'blocks'].flatMap((id) => [rect(id).left - rect('bare').left, rect(id).right - rect('bare').right])
        return { panels, bare: rect('bare'), inside: rect('inside'), inset: Math.abs(Math.abs(rect('save')[end] - form.getBoundingClientRect()[end]) - Math.abs(rect('bare')[edge] - form.getBoundingClientRect()[edge])), collapse: Math.abs(collapse.left - section.left) + Math.abs(collapse.right - section.right), plain }
      })
    })
    for (const box of boxes) {
      expect(box.collapse <= 1, JSON.stringify(box)).toBeTruthy()
      expect(
        box.panels.every((delta) => Math.abs(delta) < 0.5),
        JSON.stringify(box),
      ).toBeTruthy()
      expect(Math.max(...box.plain) <= 1, JSON.stringify(box)).toBeTruthy()
      expect(Math.abs(box.bare.left - box.inside.left) <= 1, JSON.stringify(box)).toBeTruthy()
      expect(Math.abs(box.bare.right - box.inside.right) <= 1, JSON.stringify(box)).toBeTruthy()
      expect(box.inset <= 1, JSON.stringify(box)).toBeTruthy()
    }
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('顶层 Tabs 在各种宽度与书写方向下只保留一层边框，混排字段对齐', async () => {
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
        body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'input.css', 'layout.css', 'field-shell.css', 'components.css', 'layouts.css', 'tabs.css', 'surface.css', 'block.css', 'resource.css', 'admin.css'),
      },
    },
  })
  try {
    const failures: object[] = []
    for (const width of [360, 640, 1024, 1440]) {
      await opened.page.setViewportSize({ width, height: 720 })
      const cases = await opened.page.evaluate(() => {
        const form = window.element('form')
        const tabs = window.element('.kxed-tabs')
        const input = (id: string) => window.element(`#${id}`).getBoundingClientRect()
        const border = (el: Element) => parseFloat(getComputedStyle(el).borderLeftWidth)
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
              edge: border(tabs) + border(window.element('.kxed-tab-panel')),
              left: bare.left - inside.left,
              right: bare.right - inside.right,
              span: inside.width,
            }
          }),
        )
      })
      for (const row of cases) {
        const aligned = Math.abs(row.left) <= 1 && Math.abs(row.right) <= 1
        // 无框页签不画白面板，由表单把裸字段与页签合成一张，灰边是表单的 4px 描边。
        const [frame, edge] = row.surface === 'plain' ? [4, 0] : [0, 1]
        if (!aligned || !row.span || row.frame !== frame || row.edge !== edge) failures.push({ width, ...row })
      }
    }
    expect(failures).toStrictEqual([])
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
