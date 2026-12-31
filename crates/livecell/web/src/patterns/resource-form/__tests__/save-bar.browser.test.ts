import { readFileSync } from 'node:fs'
import type { Browser, Page } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, nextFrame, openPage } from '#tests/real-browser'

// 与页面同序：核心样式在前，资源页与面板的样式按需加载、排在后面。
const STYLE = ['tokens', 'tokens-components', 'motion', 'livecell', 'input', 'field-shell', 'components', 'layouts', 'surface', 'buttons', 'button-variants', 'feedback', 'collection', 'layout', 'block', 'resource', 'admin', 'panel'].map((name) => readFileSync(`${ASSETS}${name}.css`, 'utf8')).join('\n')

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const field = (id: string) => `<div class="kxed-field" data-livecell-field="${id}"><label class="kxed-label" for="${id}">${id}</label><div class="kxed-input-wrap"><input class="kxed-input" id="${id}" data-livecell-model="field:${id}"></div></div>`
const section = (id: string, fields: number) => `<section class="kxed-section" id="${id}" data-kxed-surface="auto"><div class="kxed-section-header"><h2>${id}</h2></div><div class="kxed-section-body">${Array.from({ length: fields }, (_, index) => field(`${id}-${index}`)).join('')}</div></section>`
const alert = '<div class="kxed-alert kxed-color-red" role="alert"><div class="kxed-alert-body"><p class="kxed-alert-description">Changed by someone else.</p></div></div>'
const actions = '<div class="kxed-resource-form-actions"><span class="kxed-resource-form-unsaved" hidden>Unsaved changes</span><a class="kxed-button kxed-button-default" id="cancel" href="#">Cancel</a><button type="button" class="kxed-button" id="save">Save</button></div>'
const shell = (body: string, error = '') => `
  <div class="kxed-fly" data-livecell-page="p"><div class="kxed-panel" style="--kxed-content-max:60rem"><aside class="kxed-panel-sidebar">Menu</aside><div class="kxed-panel-main">
    <main class="kxed-panel-content"><div class="kxed-panel-content-inner"><section class="kxed-resource-page">
      <header class="kxed-resource-page-header"><h1 class="kxed-resource-page-heading">Edit</h1></header>
      <div class="kxed-resource-page-body"><div class="kxed-resource-form" id="form" data-livecell-confirm-leave="" data-livecell-validate-scope="true" data-kxed-blocks="">${body}<div class="kxed-resource-form-footer">${error}${actions}</div></div></div>
    </section></div></main>
  </div></div></div>`

const measure = (page: Page) =>
  page.evaluate(() => {
    const box = (selector: string) => window.element(selector).getBoundingClientRect()
    const bar = box('.kxed-resource-form-actions')
    const blocks = Array.from(document.querySelectorAll('.kxed-section'), (el) => el.getBoundingClientRect())
    const gray = getComputedStyle(window.element('.kxed-section')).backgroundColor
    return {
      bottom: Math.round(innerHeight - bar.bottom),
      height: bar.height,
      gaps: blocks.slice(1).map((block, index) => Math.round(block.top - blocks[index].bottom)),
      form: getComputedStyle(window.element('#form')).backgroundColor === gray,
      edges: [blocks[0].left - bar.left, bar.right - blocks[0].right, bar.right - box('#save').right].map(Math.round),
      order: box('#cancel').right < box('#save').left,
      overflow: document.documentElement.scrollWidth - innerWidth,
    }
  })

const BAR = { bottom: 0, height: 64, gaps: [16], form: false, edges: [0, 0, 0], order: true, overflow: 0 }

async function within(body: string, viewport: { width: number; height: number }, run: (page: Page) => Promise<void>) {
  const opened = await openPage(browser, body, { head: `<style>${STYLE}</style>`, viewport })
  try {
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

it('多区块表单各自成块，保存栏贴在内容区底部，长短内容与窄屏都一样', async () => {
  for (const viewport of [
    { width: 1440, height: 900 },
    { width: 390, height: 800 },
  ]) {
    for (const [name, body] of Object.entries({
      short: section('a', 1) + section('b', 1),
      long: section('a', 20) + section('b', 20),
    }))
      await within(shell(body), viewport, async (page) => {
        expect(await measure(page), `${name} ${viewport.width}`).toStrictEqual(BAR)
        await page.evaluate(() => window.scrollTo(0, document.documentElement.scrollHeight))
        await nextFrame(page)
        const end = await page.evaluate(() => window.element('.kxed-resource-form-actions').getBoundingClientRect().top - window.element('#b').getBoundingClientRect().bottom)
        expect(await measure(page), `${name} ${viewport.width} 滚到底`).toStrictEqual(BAR)
        expect(end, '最后一个区块整块露在栏的上方').toBeGreaterThanOrEqual(24)
      })
  }
  const impersonating = shell(section('a', 1) + section('b', 1))
    .replace('<section class="kxed-resource-page">', '<div class="kxed-fly-impersonating"><div class="kxed-alert kxed-alert-banner">Viewing as someone else</div>$&')
    .replace('</section></div></main>', '</section></div></div></main>')
  for (const [name, body] of Object.entries({ 分节外有字段: shell(field('bare') + section('a', 1) + section('b', 1)), 模拟登录: impersonating }))
    for (const width of [1440, 390])
      await within(body, { width, height: 900 }, async (page) => {
        expect(await measure(page), `${name} ${width}`).toStrictEqual(BAR)
      })
})

it('只有一个区块条目 Repeater 的表单与多区块表单排法相同，正文收起的条目只剩标题带', async () => {
  const item = (id: string) => section(id, 1).replace('class="kxed-section"', 'class="kxed-repeater-item kxed-section"')
  const closed = item('b').replace('class="kxed-section-body"', '$& style="display:none"')
  const repeater = `<div class="kxed-field kxed-field-sections kxed-field-wide" data-livecell-field="lines"><div class="kxed-repeater kxed-repeater-sections" role="group">${item('a')}${closed}</div></div>`
  for (const error of ['', alert])
    for (const width of [1440, 390])
      await within(shell(repeater, error), { width, height: 900 }, async (page) => {
        expect(await measure(page), `${width} ${error && '带错误条'}`).toStrictEqual(BAR)
        const look = await page.evaluate(() => {
          const [open, folded, body] = ['#a', '#b', '#a > .kxed-section-body'].map((selector) => window.element(selector))
          const { borderTopWidth, paddingInline, backgroundColor } = getComputedStyle(open)
          return { border: borderTopWidth, inset: paddingInline, gray: backgroundColor !== getComputedStyle(body).backgroundColor, folded: folded.offsetHeight }
        })
        expect(look).toStrictEqual({ border: '0px', inset: '4px', gray: true, folded: 44 })
      })
})

it('表单下面还有内容或旁边有侧栏时，按钮并进最后一个区块的灰底，不横在中间', async () => {
  const after = '<div class="kxed-table-wrap" id="after" style="height:900px">Table</div>'
  const blocks = shell(section('a', 1) + section('b', 1), alert)
  const cases = {
    下面有表格: blocks.replace('</div></div></div>\n    </section>', `</div></div>${after}</div>\n    </section>`),
    页尾: blocks.replace('</div></div></div>\n    </section>', `</div></div></div><footer class="kxed-resource-page-footer">Footer</footer>\n    </section>`),
    侧栏: blocks.replace('<div class="kxed-resource-page-body">', '<div class="kxed-resource-page-layout" data-sidebar="end"><div class="kxed-resource-page-main">').replace('</div></div></div>\n    </section>', '</div></div></div><aside class="kxed-resource-page-sidebar">Side</aside></div>\n    </section>'),
  }
  for (const [name, body] of Object.entries(cases)) {
    expect(body, name).not.toBe(blocks)
    for (const width of [1440, 390])
      await within(body, { width, height: 900 }, async (page) => {
        const got = await page.evaluate(() => {
          const [last, footer, save, strip] = ['#b', '.kxed-resource-form-footer', '#save', '.kxed-alert'].map((selector) => window.element(selector))
          const [block, foot, button, error] = [last, footer, save, strip].map((el) => el.getBoundingClientRect())
          const [style, blockStyle] = [getComputedStyle(footer), getComputedStyle(last)]
          return {
            position: style.position,
            joined: Math.round(foot.top - block.bottom),
            sides: [foot.left - block.left, block.right - foot.right].map(Math.round),
            gray: style.backgroundColor === blockStyle.backgroundColor,
            corners: [blockStyle.borderBottomLeftRadius, style.borderTopLeftRadius, style.borderBottomLeftRadius],
            save: Math.round(foot.right - button.right),
            error: Math.round(error.left - foot.left),
            padding: getComputedStyle(document.documentElement).scrollPaddingBottom,
          }
        })
        expect(got, `${name} ${width}`).toStrictEqual({ position: 'static', joined: 0, sides: [0, 0], gray: true, corners: ['0px', '0px', '12px'], save: 25, error: 4, padding: 'auto' })
      })
  }
})

it('键盘聚焦与报错定位的字段停在保存栏和错误条的上方', async () => {
  for (const [error, width] of [
    ['', 1440],
    [alert, 1440],
    [alert, 390],
  ] as const)
    await within(shell(section('a', 20) + section('b', 20), error), { width, height: 700 }, async (page) => {
      await page.focus('#a-0')
      for (let index = 1; index < 40; index += 1) {
        await page.keyboard.press('Tab')
        const [id, room] = await page.evaluate(() => {
          const active = window.element('input:focus')
          return [active.id, window.element('.kxed-resource-form-footer').getBoundingClientRect().top - active.getBoundingClientRect().bottom]
        })
        expect(room, `${id} ${width}`).toBeGreaterThanOrEqual(0)
      }
      const joined = await page.evaluate(() => {
        const strip = document.querySelector('.kxed-alert')?.getBoundingClientRect()
        const bar = window.element('.kxed-resource-form-actions').getBoundingClientRect()
        return !strip || (strip.bottom === bar.top && strip.left === bar.left && strip.right === bar.right)
      })
      expect(joined, '错误条紧贴在栏上方，与栏同宽').toBe(true)

      await page.evaluate(() => {
        window.element('#b-19').setAttribute('data-livecell-rules', JSON.stringify([{ rule: 'required', message: 'Required' }]))
        const save = window.element('#save')
        save.dataset.livecellClick = 'save'
        save.dataset.livecellValidate = 'true'
        window.scrollTo(0, 0)
      })
      await page.click('#save')
      await page.waitForFunction(() => document.activeElement?.id === 'b-19')
      await page.waitForFunction(() => {
        const { top, bottom } = window.element('#b-19').getBoundingClientRect()
        return top > 0 && bottom <= window.element('.kxed-resource-form-footer').getBoundingClientRect().top
      })
    })
})

it('改了字段按钮左边就说明还有修改没保存，改回原值又收起', async () => {
  await within(shell(section('a', 1) + section('b', 1)), { width: 1440, height: 900 }, async (page) => {
    const note = page.locator('.kxed-resource-form-unsaved')
    expect(await note.isVisible()).toBe(false)
    await page.fill('#b-0', 'x')
    await note.waitFor({ state: 'visible' })
    expect(await page.evaluate(() => window.element('#cancel').getBoundingClientRect().left - window.element('.kxed-resource-form-unsaved').getBoundingClientRect().right)).toBe(8)
    await page.fill('#b-0', '')
    await note.waitFor({ state: 'hidden' })
  })
})
