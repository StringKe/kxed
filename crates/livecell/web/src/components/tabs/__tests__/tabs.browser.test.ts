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

it('放不下的页签留在一行横向滚动，当前页签与方向键走到的页签都在可见范围内，页面不跟着滚', async () => {
  const looks = { plain: '', card: ' kxed-tabs-card', contained: ' kxed-tabs-contained', bottom: ' kxed-tabs-bottom', compact: ' kxed-tabs-compact' }
  const html = `<div style="height:2000px"></div>${Object.entries(looks)
    .flatMap(([name, look]) => ['ltr', 'rtl'].map((dir) => `<div dir="${dir}" style="width:320px">${tabs(`${name}-${dir}`, { look, count: 14 })}</div>`))
    .join('')}`
  await within(html, async (page) => {
    for (const name of Object.keys(looks))
      for (const dir of ['ltr', 'rtl']) {
        const id = `${name}-${dir}`
        const read = (index: number) =>
          page.evaluate(
            ([id, index]) => {
              const list = window.element(`#${id}-list`)
              const [box, tab] = [list, window.element(`#${id}-tab-${index}`)].map((el) => el.getBoundingClientRect())
              return {
                rows: new Set(Array.from(list.querySelectorAll<HTMLElement>('.kxed-tab'), (el) => el.offsetTop)).size,
                shown: tab.left >= box.left - 1 && tab.right <= box.right + 1,
                tall: list.scrollHeight - list.clientHeight,
                scrollY,
              }
            },
            [id, index] as const,
          )
        const kept = { rows: 1, shown: true, tall: 0, scrollY: 0 }
        expect(await read(0), id).toStrictEqual(kept)
        await page.evaluate((id) => window.element(`#${id}-tab-12`).click(), id)
        await page.waitForFunction((id) => Math.abs(window.element(`#${id}-list`).scrollLeft) > 100, id)
        expect(await read(12), `${id} 切到末尾`).toStrictEqual(kept)
        // 页签没换时，用户自己滚开的位置留着。
        await page.evaluate((id) => {
          window.element(`#${id}-list`).scrollLeft = 0
          window.element(`#${id}-tab-3`).setAttribute('aria-invalid', 'true')
        }, id)
        await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))))
        expect(await page.evaluate((id) => window.element(`#${id}-list`).scrollLeft, id), id).toBe(0)
        await page.evaluate((id) => window.element(`#${id}-tab-0`).focus({ preventScroll: true }), id)
        await page.keyboard.press('End')
        expect({ ...(await read(13)), scrollY: 0 }, `${id} 方向键`).toStrictEqual(kept)
        await page.evaluate(() => window.scrollTo(0, 0))
      }
  })
})

it('放不下时只有还有内容的一侧渐隐，当前页签滚到边上时下划线不跟着淡', async () => {
  const looks = { plain: '', bottom: ' kxed-tabs-bottom', contained: ' kxed-tabs-contained' }
  const paint = '<style>.kxed-tab[aria-selected="true"] { background: rgb(0, 0, 255) !important; color: transparent !important }</style>'
  for (const dir of ['ltr', 'rtl'])
    for (const [name, look] of Object.entries(looks))
      await within(`${paint}<div dir="${dir}" style="width:320px">${tabs('many', { look, count: 14 })}${tabs('fits', { look, count: 1 })}</div>`, async (page) => {
        const edges = (id: string) => page.evaluate((id) => ['start', 'end'].map((side) => window.element(`#${id}-list`).hasAttribute(`data-kxed-edge-${side}`)), id)
        expect([await edges('many'), await edges('fits'), await styles(page, '#fits-list', 'mask-image')], `${name} ${dir}`).toStrictEqual([[false, true], [false, false], ['none']])
        await page.evaluate((rtl) => window.element('#many-list').scrollBy(rtl ? -40 : 40, 0), dir === 'rtl')
        await page.waitForFunction(() => window.element('#many-list').hasAttribute('data-kxed-edge-start'))
        const shot = (await page.screenshot()).toString('base64')
        const got = await page.evaluate(
          async ({ shot, rtl, top }) => {
            const image = new Image()
            image.src = `data:image/png;base64,${shot}`
            await image.decode()
            const canvas = new OffscreenCanvas(image.width, image.height).getContext('2d', { willReadFrequently: true })
            if (!canvas) throw new Error('no canvas')
            canvas.drawImage(image, 0, 0)
            const box = window.element('#many-list').getBoundingClientRect()
            const x = rtl ? box.right - 3 : box.left + 2
            const at = (x: number, y: number) => `rgb(${Array.from(canvas.getImageData(Math.floor(x), Math.floor(y), 1, 1).data.slice(0, 3)).join(', ')})`
            return { line: at(x, top ? box.top + 1 : box.bottom - 1), edge: at(x, box.top + box.height / 2), inside: at(rtl ? x - 38 : x + 38, box.top + box.height / 2) }
          },
          { shot, rtl: dir === 'rtl', top: name === 'bottom' },
        )
        expect(got.line, `${name} ${dir} 下划线`).toBe(await token(page, '--kxed-primary', 'color'))
        expect(got.inside, `${name} ${dir} 渐隐区之外`).toBe('rgb(0, 0, 255)')
        expect(got.edge, `${name} ${dir} 渐隐`).not.toBe(got.inside)
      })
})

it('页签条在下方或两侧时，选中页签的线仍是主色', async () => {
  const sides = { bottom: 'border-top', start: 'border-right', end: 'border-left' }
  await within(
    Object.keys(sides)
      .map((side) => tabs(side, { look: ` kxed-tabs-${side}` }))
      .join(''),
    async (page) => {
      const line = `2px solid ${await token(page, '--kxed-primary', 'color')}`
      for (const [id, side] of Object.entries(sides)) expect(await styles(page, `#${id}-tab-0`, side), id).toStrictEqual([line])
    },
  )
})

it('普通滚轮在页签条上横向滚动，到头后页面接着滚，带横向量的触控板不拦', async () => {
  for (const dir of ['ltr', 'rtl'])
    await within(`<div dir="${dir}" style="width:320px">${tabs('many', { count: 14 })}</div><div style="height:3000px"></div>`, async (page) => {
      const read = () => page.evaluate(() => ({ along: Math.abs(window.element('#many-list').scrollLeft), page: scrollY }))
      const end = await page.evaluate(() => window.element('#many-list').scrollWidth - window.element('#many-list').clientWidth)
      await page.hover('#many-tab-0')
      await page.mouse.wheel(0, 100)
      await page.waitForFunction(() => window.element('#many-list').scrollLeft !== 0)
      expect(await read(), dir).toStrictEqual({ along: 100, page: 0 })
      const taken = (init: { deltaX?: number; deltaY: number; deltaMode?: number; ctrlKey?: boolean; shiftKey?: boolean }) => page.evaluate((init) => !window.element('#many-list').dispatchEvent(new WheelEvent('wheel', { bubbles: true, cancelable: true, ...init })), init)
      expect([await taken({ deltaX: 3, deltaY: 50 }), await taken({ deltaY: 50, ctrlKey: true }), await taken({ deltaY: 50, shiftKey: true })], `${dir} 留给浏览器`).toStrictEqual([false, false, false])
      expect(await taken({ deltaY: 2, deltaMode: 1 }), `${dir} 按行计的滚轮`).toBe(true)
      expect((await read()).along, dir).toBe(132)
      await page.mouse.wheel(0, 5000)
      await page.waitForFunction((end) => Math.abs(window.element('#many-list').scrollLeft) >= end - 1, end)
      expect((await read()).page, `${dir} 滚到头之前`).toBe(0)
      // 浏览器把连着的滚轮算成同一次滚动，隔开才会重新找滚动对象。
      await page.waitForTimeout(600)
      await page.mouse.wheel(0, 200)
      await page.waitForFunction(() => scrollY > 0)
    })
})

it('页签条放不下时不留滚动条的位置，带完成标记的选中页签仍是主色下划线', async () => {
  const mark = '<span class="kxed-tab-mark"><span aria-hidden="true"><svg viewBox="0 0 24 24"></svg></span><span class="kxed-sr-only">Complete</span></span>'
  await within(`<div style="width: 20rem">${tabs('langs', { count: 8 }).replace('Language 0</button>', `Language 0${mark}</button>`)}</div>`, async (page) => {
    const [underline] = await styles(page, '#langs-tab-0', 'border-bottom-color')
    expect(underline).toBe(await token(page, '--kxed-primary', 'color'))
    const [markColor] = await styles(page, '#langs-tab-0 .kxed-tab-mark', 'color')
    expect(markColor).toBe(await token(page, '--kxed-success-text', 'color'))
    // 测试浏览器一律藏起滚动条，量不出它占的高度，只能看声明。
    expect(await styles(page, '#langs-list', 'overflow-x', 'scrollbar-width')).toStrictEqual(['auto', 'none'])
    expect(await page.locator('#langs-list').evaluate((list) => list.scrollWidth > list.clientWidth)).toBe(true)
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
