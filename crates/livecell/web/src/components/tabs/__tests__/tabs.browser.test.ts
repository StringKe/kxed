import { readFileSync } from 'node:fs'
import type { Browser, Page } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const css = ['tokens.css', 'tokens-components.css', 'livecell.css', 'input.css', 'field-shell.css', 'components.css', 'layouts.css', 'surface.css', 'tabs.css'].map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

// 与 SDUI Tabs 的输出同构。
const tab = (id: string, index: number) =>
  `<button id="${id}-tab-${index}" class="kxed-tab" type="button" role="tab" aria-selected="${index === 0}" aria-controls="${id}-panel-${index}" tabindex="${index === 0 ? 0 : -1}" x-bind:aria-selected="active === ${index}" x-bind:tabindex="active === ${index} ? 0 : -1" x-on:click="activate(${index})">Language ${index}</button>`
const panel = (id: string, index: number, body: string) => `<div id="${id}-panel-${index}" class="kxed-tab-panel" role="tabpanel" aria-labelledby="${id}-tab-${index}" x-cloak x-show="active === ${index}">${body}</div>`
const label = (hidden: boolean) => (index: number) => `<div class="kxed-field" data-livecell-field="f${index}"><label class="kxed-label${hidden ? ' kxed-sr-only' : ''}" for="f${index}">Banner</label><input id="f${index}" class="kxed-input"></div>`
interface TabsOptions {
  look?: string
  surface?: string
  size?: string
  count?: number
  body?: (index: number) => string
}
const tabs = (id: string, { look = '', surface = 'auto', size = 'sm', count = 3, body = () => '<p>Body</p>' }: TabsOptions = {}): string => {
  const all = Array.from({ length: count }, (_, index) => index)
  return `<div id="${id}" class="kxed-tabs${look}" data-kxed-surface="${surface}" x-data="kxedTabs({active: 0})"><div id="${id}-list" class="kxed-tab-list" role="tablist" data-livecell-tabs data-kxed-size="${size}">${all.map((index) => tab(id, index)).join('')}</div>${all.map((index) => panel(id, index, body(index))).join('')}</div>`
}
const compact = { look: ' kxed-tabs-compact', surface: 'plain', size: 'xs' }

async function within(html: string, run: (page: Page) => Promise<void>) {
  const opened = await openPage(browser, html, { head: '<link rel="stylesheet" href="/tabs.css">', files: { '/tabs.css': { type: 'text/css', body: css } } })
  try {
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

const styles = (page: Page, selector: string, ...names: string[]) =>
  page.evaluate(
    ([selector, names]) => {
      const style = getComputedStyle(window.element(selector))
      return names.map((name) => style.getPropertyValue(name))
    },
    [selector, names] as const,
  )
const token = (page: Page, name: string, property: string) =>
  page.evaluate(
    ([name, property]) => {
      const probe = document.body.appendChild(document.createElement('i'))
      probe.style.setProperty(property, `var(${name})`)
      const value = getComputedStyle(probe).getPropertyValue(property)
      probe.remove()
      return value
    },
    [name, property],
  )

it('点击只切换本页签栏的面板', async () => {
  await within(tabs('outer', { body: (index) => (index === 1 ? tabs('inner') : '<p>Body</p>') }), async (page) => {
    await page.click('#outer-tab-1')
    await page.locator('#inner').waitFor({ state: 'visible' })
    await page.click('#inner-tab-2')
    await page.locator('#inner-panel-2').waitFor({ state: 'visible' })
    expect(await page.isVisible('#outer-panel-1')).toBe(true)
    expect(await page.isVisible('#outer-panel-0')).toBe(false)
    expect(await page.isVisible('#inner-panel-0')).toBe(false)
    expect(await page.locator('#outer-list [role=tab]').evaluateAll((all) => all.map((el) => [el.getAttribute('aria-selected'), el.tabIndex]))).toStrictEqual([
      ['false', -1],
      ['true', 0],
      ['false', -1],
    ])
  })
})

it('左右方向键按阅读方向移动焦点，按 Enter 切换', async () => {
  for (const [dir, forward, back] of [
    ['ltr', 'ArrowRight', 'ArrowLeft'],
    ['rtl', 'ArrowLeft', 'ArrowRight'],
  ])
    await within(`<div dir="${dir}">${tabs('t')}</div>`, async (page) => {
      await page.focus('#t-tab-0')
      const seen: string[] = []
      for (const key of [forward, forward, forward, back]) {
        await page.keyboard.press(key)
        seen.push(await page.evaluate(() => window.defined(document.activeElement).id))
      }
      expect(seen, dir).toStrictEqual(['t-tab-1', 't-tab-2', 't-tab-0', 't-tab-2'])
      expect(await page.isVisible('#t-panel-0')).toBe(true)
      await page.keyboard.press('Enter')
      await page.locator('#t-panel-2').waitFor({ state: 'visible' })
      expect(await page.getAttribute('#t-tab-2', 'aria-selected')).toBe('true')
    })
})

it('本地化页签里隐藏的字段标签不占位置，但仍作为控件名称', async () => {
  await within(`${tabs('hidden', { ...compact, body: label(true) })}<div id="shown-host">${tabs('shown', { ...compact, body: (index) => label(false)(index + 10) })}</div>`, async (page) => {
    const height = (id: string) => page.evaluate((id) => window.element(`#${id}`).getBoundingClientRect().height, id)
    expect(await height('hidden-panel-0')).toBe(await height('f0'))
    expect((await height('shown-panel-0')) > (await height('f10'))).toBeTruthy()
    expect(await page.getByRole('textbox', { name: 'Banner' }).count()).toBe(2)
    await page.click('#hidden-tab-1')
    await page.locator('#f1').waitFor({ state: 'visible' })
    expect(await height('hidden-panel-1')).toBe(await height('f1'))
  })
})

it('compact 页签栏是与页签同宽的胶囊，放不下时滚动而不换行', async () => {
  await within(`<div style="width:600px">${tabs('wide', compact)}</div><div style="width:160px">${tabs('narrow', { ...compact, count: 6 })}</div>`, async (page) => {
    const box = (id: string) =>
      page.evaluate((id) => {
        const list = window.element(`#${id}`)
        return { width: list.offsetWidth, height: list.offsetHeight, scrolls: list.scrollWidth > list.clientWidth }
      }, id)
    const [wide, narrow] = [await box('wide-list'), await box('narrow-list')]
    expect(wide.width < 600 && !wide.scrolls).toBeTruthy()
    expect({ width: narrow.width, scrolls: narrow.scrolls }).toStrictEqual({ width: 160, scrolls: true })
    expect(await page.evaluate(() => new Set(Array.from(document.querySelectorAll<HTMLElement>('#narrow-list .kxed-tab'), (el) => el.offsetTop)).size)).toBe(1)
    expect(await styles(page, '#wide-list', 'background-color', 'box-shadow')).toStrictEqual([await token(page, '--kxed-segmented-bg', 'background-color'), 'none'])
    expect(await styles(page, '#wide-tab-0', 'background-color', 'border-bottom-width', 'box-shadow')).toStrictEqual([await token(page, '--kxed-segmented-thumb', 'background-color'), '0px', await token(page, '--kxed-shadow-xs', 'box-shadow')])
  })
})

it('contained 页签嵌在任何位置都给页签栏与面板加框', async () => {
  const contained = { look: ' kxed-tabs-contained' }
  const html = `${tabs('top', contained)}
    <div style="--kxed-surface-pad:40px">${tabs('padded', contained)}</div>
    <section class="kxed-section" data-kxed-surface="auto"><div class="kxed-section-body">${tabs('nested', contained)}${tabs('plain', { ...contained, surface: 'plain' })}</div></section>`
  await within(html, async (page) => {
    const [divider, roomy, snug] = [await token(page, '--kxed-divider', 'background-color'), await token(page, '--kxed-space-5', 'width'), await token(page, '--kxed-space-4', 'width')]
    for (const [id, inset] of [
      ['top', roomy],
      ['padded', roomy],
      ['nested', snug],
      ['plain', snug],
    ]) {
      expect(await styles(page, `#${id}`, 'padding', 'row-gap', 'border-top-width', 'border-top-color', 'overflow'), id).toStrictEqual(['0px', '0px', '1px', divider, 'visible'])
      expect(await styles(page, `#${id}-panel-0`, 'padding'), id).toStrictEqual([inset])
    }
    const flush = await page.evaluate(() => window.element('#nested').clientWidth === window.element('#nested-list').offsetWidth)
    expect(flush).toBe(true)
  })
})
