import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { expectAccessible } from '#tests/axe'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'
import type { Browser } from 'playwright-core'

const sheets = ['tokens', 'tokens-components', 'color', 'livecell', 'widget', 'widget-chrome', 'display', 'stat']
const head = `<style>${sheets.map((name) => readFileSync(ASSETS + name + '.css', 'utf8')).join('\n')}</style>`
let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

// 结构与 Stat 的输出一致。
const icon = '<span class="kxed-stat-icon" aria-hidden="true"><svg viewBox="0 0 24 24"></svg></span>'
const chip = (color: string, text: string) => `<span class="kxed-stat-compare kxed-color-${color}"><span class="kxed-stat-trend" aria-hidden="true"><svg viewBox="0 0 24 24"></svg></span>${text}</span>`
const card = (id: string, width: number, value: string, meta = '') => `<div class="kxed-stat" id="${id}" style="width:${width}px"><span class="kxed-stat-label">${id}</span>${icon}${value}<div class="kxed-stat-meta">${meta}<span class="kxed-stat-description">note</span></div></div>`
const figure = (text: string) => `<span class="kxed-stat-value" style="--kxed-stat-chars:${text.length}">${text}</span>`
const bars = '<div class="kxed-stat-foot"><svg class="kxed-stat-chart" viewBox="0 0 240 48" preserveAspectRatio="none" aria-hidden="true"><rect class="kxed-stat-bar" x="0" y="0" width="10" height="40"></rect><rect class="kxed-stat-bar" x="20" y="0" width="10" height="40"></rect></svg></div>'

const cards = [
  card('wide', 240, '<span class="kxed-stat-value">438</span>', chip('success', '12.1%') + chip('danger', '3.2%') + chip('gray', '0.0%') + '<span class="kxed-stat-badge kxed-color-warning">check</span>'),
  card('narrow', 180, '<span class="kxed-stat-value">438</span>'),
  card('long', 200, figure('-128,496,012.50')),
  card('chart', 240, `<span class="kxed-stat-value">9</span>`).replace(/<\/div>$/, `${bars}</div>`),
].join('')
// 新外观只在后台外壳里生效。
const body = `<div class="kxed-fly">${cards}</div>`

it('后台外壳外保持基础外观：图标在左侧 46px，不画箭头图标', async () => {
  const { page, close } = await openPage(browser, cards, { head, viewport: { width: 1280, height: 900 }, runtime: false })
  try {
    const layout = await page.evaluate(() => {
      const rect = (selector: string) => window.element(selector).getBoundingClientRect()
      return {
        icon: { left: rect('#wide .kxed-stat-icon').left - rect('#wide').left, width: rect('#wide .kxed-stat-icon').width },
        arrow: getComputedStyle(window.element('#wide .kxed-stat-trend > svg')).display,
      }
    })
    // 内边距 16 加描边 1。
    expect(layout.icon).toStrictEqual({ left: 17, width: 46 })
    expect(layout.arrow).toBe('none')
  } finally {
    await close()
  }
})

it('图标块在右上角，窄卡去掉图标并缩小数字，长数字不换行，末根柱实色', async () => {
  const { page, close } = await openPage(browser, body, { head, viewport: { width: 1280, height: 900 }, runtime: false })
  try {
    const layout = await page.evaluate(() => {
      const rect = (selector: string) => window.element(selector).getBoundingClientRect()
      const style = (selector: string) => getComputedStyle(window.element(selector))
      return {
        icon: { top: rect('#wide .kxed-stat-icon').top - rect('#wide').top, right: rect('#wide').right - rect('#wide .kxed-stat-icon').right, width: rect('#wide .kxed-stat-icon').width },
        narrowIcon: rect('#narrow .kxed-stat-icon').width,
        sizes: [style('#wide .kxed-stat-value').fontSize, style('#narrow .kxed-stat-value').fontSize],
        longHeight: rect('#long .kxed-stat-value').height,
        longOverflow: window.element('#long').scrollWidth - window.element('#long').clientWidth,
        fills: [...document.querySelectorAll('#chart .kxed-stat-bar')].map((bar) => getComputedStyle(bar).fill),
        radius: style('#wide').borderTopLeftRadius,
      }
    })
    // 内边距 16 加描边 1。
    expect(layout.icon).toStrictEqual({ top: 17, right: 17, width: 32 })
    expect(layout.narrowIcon).toBe(0)
    expect(layout.sizes).toStrictEqual(['30px', '24px'])
    expect(layout.longHeight).toBeLessThan(40)
    expect(layout.longOverflow).toBeLessThanOrEqual(0)
    expect(layout.fills[0]).not.toBe(layout.fills[1])
    expect(layout.radius).toBe('12px')
    await expectAccessible(page)
  } finally {
    await close()
  }
})

it('并排指标无底色、竖线分隔，窄格保留指标名前的小图标，换行后每行首格的竖线被裁掉', async () => {
  const cells = ['open', 'click', 'join'].map((id) => card(id, 0, '<span class="kxed-stat-value">73</span>').replace(' style="width:0px"', '')).join('')
  const grid = (id: string, width: number) => `<div id="${id}" class="kxed-stat-grid kxed-stat-divided" style="width:${width}px">${cells.replaceAll('id="', `id="${id}-`)}</div>`
  const markup = `<div class="kxed-fly">${grid('row', 340)}${grid('wrap', 130)}</div>`
  const { page, close } = await openPage(browser, markup, { head, viewport: { width: 1280, height: 900 }, runtime: false })
  try {
    const layout = await page.evaluate(() => {
      const rect = (selector: string) => window.element(selector).getBoundingClientRect()
      const line = (selector: string) => rect(selector).left + parseFloat(getComputedStyle(window.element(selector), '::before').insetInlineStart)
      return {
        tops: ['open', 'click', 'join'].map((id) => rect(`#row-${id}`).top - rect('#row').top),
        background: getComputedStyle(window.element('#row-open')).backgroundColor,
        icon: rect('#row-open .kxed-stat-icon').width,
        iconBeforeLabel: rect('#row-open .kxed-stat-icon').right <= rect('#row-open .kxed-stat-label').left,
        first: line('#row-open') < rect('#row').left,
        second: line('#row-click') > rect('#row').left,
        wrapped: rect('#wrap-click').top > rect('#wrap-open').top && line('#wrap-click') < rect('#wrap').left,
      }
    })
    expect(layout).toStrictEqual({ tops: [0, 0, 0], background: 'rgba(0, 0, 0, 0)', icon: 16, iconBeforeLabel: true, first: true, second: true, wrapped: true })
  } finally {
    await close()
  }
})

it('并排指标在 285px 面板里三格同行，长数字整格换行而不截断', async () => {
  const grid = (id: string, values: string[]) => `<div id="${id}" class="kxed-stat-grid kxed-stat-divided" style="width:285px">${values.map((value, index) => card(`${id}-${index}`, 0, figure(value)).replace(' style="width:0px"', '')).join('')}</div>`
  const markup = `<div class="kxed-fly">${grid('short', ['538', '135', '52'])}${grid('long', ['1,262,167.89', '135', '52'])}</div>`
  const { page, close } = await openPage(browser, markup, { head, viewport: { width: 1280, height: 900 }, runtime: false })
  try {
    const layout = await page.evaluate(() => {
      const cells = (id: string) => [0, 1, 2].map((index) => window.element(`#${id}-${index}`))
      const value = window.element('#long-0 .kxed-stat-value')
      return {
        shortRows: new Set(cells('short').map((cell) => cell.getBoundingClientRect().top)).size,
        longRows: new Set(cells('long').map((cell) => cell.getBoundingClientRect().top)).size,
        longLines: Math.round(value.getBoundingClientRect().height / parseFloat(getComputedStyle(value).lineHeight)),
        clipped: [...cells('short'), ...cells('long')].filter((cell) => cell.scrollWidth > cell.clientWidth).length,
      }
    })
    expect(layout).toStrictEqual({ shortRows: 1, longRows: 2, longLines: 1, clipped: 0 })
  } finally {
    await close()
  }
})

it('并排指标的指标名折行时各格数字仍在一条线上，图标对齐首行', async () => {
  // 页面上指标名与图标在前、没有说明行。
  const cell = (id: string, label: string) => `<div class="kxed-stat" id="${id}"><span class="kxed-stat-label">${label}</span>${icon}${figure('73')}</div>`
  const markup = `<div class="kxed-fly"><div class="kxed-stat-grid kxed-stat-divided" style="width:285px">${cell('a', '打开次数')}${cell('b', '站点外跳点击次数合计')}${cell('c', '新注册')}</div></div>`
  const { page, close } = await openPage(browser, markup, { head, viewport: { width: 1280, height: 900 }, runtime: false })
  try {
    const layout = await page.evaluate(() => {
      const rect = (selector: string) => window.element(selector).getBoundingClientRect()
      const label = window.element('#b .kxed-stat-label')
      return {
        wrapped: label.getBoundingClientRect().height > parseFloat(getComputedStyle(label).lineHeight) * 1.5,
        values: new Set(['#a', '#b', '#c'].map((id) => Math.round(rect(`${id} .kxed-stat-value`).top))).size,
        iconTop: Math.round(rect('#b .kxed-stat-icon').top - rect('#b .kxed-stat-label').top),
        fontSize: getComputedStyle(label).fontSize,
      }
    })
    expect(layout).toStrictEqual({ wrapped: true, values: 1, iconTop: 0, fontSize: '12px' })
  } finally {
    await close()
  }
})

it('深色主题下卡片换底色，标签与文字对比度仍达标', async () => {
  const { page, close } = await openPage(browser, body, { head, viewport: { width: 1280, height: 900 }, runtime: false })
  try {
    const background = () => page.locator('#wide').evaluate((el) => getComputedStyle(el).backgroundColor)
    const light = await background()
    await page.evaluate(() => {
      document.documentElement.dataset.kxedTheme = 'dark'
    })
    await expect.poll(background).not.toBe(light)
    await expectAccessible(page)
  } finally {
    await close()
  }
})
