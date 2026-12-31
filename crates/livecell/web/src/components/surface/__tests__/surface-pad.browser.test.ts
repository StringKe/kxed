import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const css = (...names: string[]) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

it('外层容器设置的内边距变量覆盖各组件默认值', async () => {
  const body = `
    <div style="--kxed-surface-pad: 7px; --kxed-card-pad: 9px">
      <section id="section" class="kxed-section" data-kxed-surface="card">text</section>
      <div class="kxed-card" data-kxed-surface="card"><div id="card" class="kxed-card-body">text</div></div>
    </div>
    <div style="--kxed-collapse-pad-x: 11px">
      <div class="kxed-collapse"><details class="kxed-collapse-panel" open><summary id="outer" class="kxed-collapse-header">a</summary>
        <div class="kxed-collapse-body"><div class="kxed-collapse"><details class="kxed-collapse-panel" open><summary id="inner" class="kxed-collapse-header">b</summary></details></div></div>
      </details></div>
    </div>`
  const opened = await openPage(browser, body, {
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'layouts.css', 'card.css', 'collapse.css', 'surface.css') } },
  })
  try {
    const padding = await opened.page.evaluate(() => ['section', 'card', 'outer', 'inner'].map((id) => getComputedStyle(window.element(`#${id}`)).paddingLeft))
    expect(padding.slice(0, 3)).toStrictEqual(['7px', '9px', '11px'])
    // 嵌套的折叠组回到默认内边距，不继承外层组的赋值。
    expect(padding[3]).not.toBe('11px')
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('嵌在另一个容器里的容器保持自己的内边距', async () => {
  const body = `
    <div class="kxed-fly"><div class="kxed-resource-page-body">
      <div id="detail" class="kxed-infolist" data-kxed-surface="auto">
        <section id="nested" class="kxed-section" data-kxed-surface="card">text</section>
      </div>
    </div></div>
    <div class="kxed-card" data-kxed-surface="card"><div class="kxed-card-body">
      <fieldset id="group" class="kxed-fieldset" data-kxed-surface="card"><div id="bleed" class="kxed-card-section">text</div></fieldset>
    </div></div>`
  const opened = await openPage(browser, body, {
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'layouts.css', 'surface.css', 'card.css', 'block.css', 'admin.css') } },
  })
  try {
    await opened.page.setViewportSize({ width: 390, height: 800 })
    const read = await opened.page.evaluate(() => {
      const style = (id: string) => getComputedStyle(window.element(`#${id}`))
      return { detail: style('detail').paddingLeft, nested: style('nested').paddingLeft, group: style('group').paddingLeft, bleed: style('bleed').marginLeft }
    })
    // 详情页只收窄最外层，里面的分节不跟着变。
    expect(read.detail).toBe('16px')
    expect(read.nested).toBe('24px')
    // CardSection 外扩的量等于它所在那一层的内边距。
    expect(read.bleed).toBe(`-${read.group}`)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

const section = '<section class="kxed-section" data-kxed-surface="auto"><div class="kxed-section-header"><h2>Title</h2></div><div class="kxed-section-body">text</div></section>'

it('auto 分节放在自带边框的宿主、弹窗与抽屉里时，灰底、标题带与白面板一起去掉', async () => {
  const hosts = {
    page: section,
    separated: `<div class="kxed-collapse" data-kxed-surface="separated"><div class="kxed-collapse-item">${section}</div></div>`,
    builder: `<div class="kxed-builder-block">${section}</div>`,
    repeater: `<div class="kxed-repeater-item">${section}</div>`,
    modal: `<div class="kxed-modal-body">${section}</div>`,
    drawer: `<div class="kxed-drawer-body">${section}</div>`,
    wizard: `<form class="kxed-resource-form"><div class="kxed-wizard">${section}</div></form>`,
  }
  const body = `<div class="kxed-fly">${Object.entries(hosts)
    .map(([id, html]) => `<div id="${id}">${html}</div>`)
    .join('')}</div>`
  const opened = await openPage(browser, body, {
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'layouts.css', 'surface.css', 'collapse.css', 'block.css', 'admin.css') } },
  })
  try {
    const read = await opened.page.evaluate(
      (ids) =>
        ids.map((id) => {
          const style = (selector: string) => getComputedStyle(window.element(`#${id} ${selector}`))
          return [id, style('.kxed-section').backgroundColor, style('.kxed-section-header').paddingLeft, style('.kxed-section-body').borderTopWidth]
        }),
      Object.keys(hosts),
    )
    expect(read).toStrictEqual(Object.keys(hosts).map((id) => (id === 'page' ? [id, 'rgb(233, 236, 239)', '16px', '1px'] : [id, 'rgba(0, 0, 0, 0)', '0px', '0px'])))
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('页面主体与主栏里只有纯字段表单自己画白面板与 4px 灰边', async () => {
  const forms: Record<string, [string, string]> = {
    bare: ['text', '4px'],
    card: ['<div class="kxed-card" data-kxed-surface="auto"></div>', '0px'],
    collapse: ['<div class="kxed-grid"><div class="kxed-collapse" data-kxed-surface="auto"></div></div>', '0px'],
  }
  const column = (name: string) =>
    `<div class="kxed-resource-page-${name}">${Object.entries(forms)
      .map(([id, [html]]) => `<form id="${name}-${id}" class="kxed-resource-form">${html}</form>`)
      .join('')}</div>`
  const opened = await openPage(browser, `<div class="kxed-fly">${column('body')}${column('main')}</div>`, {
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'surface.css', 'block.css', 'admin.css', 'resource.css') } },
  })
  try {
    for (const name of ['body', 'main']) for (const [id, [, width]] of Object.entries(forms)) expect(await opened.page.evaluate((id) => getComputedStyle(window.element(`#${id}`)).borderTopWidth, `${name}-${id}`), `${name}-${id}`).toBe(width)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
