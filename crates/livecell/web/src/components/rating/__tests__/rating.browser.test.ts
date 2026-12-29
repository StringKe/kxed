import { readFileSync } from 'node:fs'
import type { Browser, Page } from 'playwright-core'
import { defined } from '#tests/defined'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const head = `${['tokens', 'tokens-components', 'livecell', 'rating'].map((name) => `<style>${readFileSync(ASSETS + name + '.css', 'utf8')}</style>`).join('')}<style>*{transition:none!important}</style>`

// 与 Rating 字段的输出同构：清除键在最前，分值从低到高，半星模式下每颗星先半星后整星。
function rating({ half = false, checked = 3, dir = 'ltr' } = {}) {
  const option = (value: number, label: string) => `<input class="kxed-sr-only kxed-rating-input" type="radio" name="r" id="r-${value}" value="${value}"${value === checked ? ' checked' : ''}><label class="${label}" for="r-${value}"><svg viewBox="0 0 24 24" fill="currentColor"><path d="M4 4h16v16H4z"/></svg></label>`
  const values = Array.from({ length: half ? 10 : 5 }, (_, i) => (i + 1) / (half ? 2 : 1))
  const stars = values.map((value) => option(value, `kxed-rating-star${Number.isInteger(value) ? '' : ' kxed-rating-star-half'}`))
  return `<div dir="${dir}"><div class="kxed-rating" role="radiogroup"${half ? ' data-kxed-half' : ''}>${option(0, 'kxed-rating-clear')}${stars.join('')}</div></div>`
}

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(body: string, run: (page: Page) => Promise<void>) {
  const opened = await openPage(browser, body, { head, runtime: false })
  try {
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

// 按分值顺序读每颗星：是否点亮、是否放大、左缘位置。
const stars = (page: Page) =>
  page.evaluate(() => {
    const empty = getComputedStyle(window.element('.kxed-rating-clear')).color
    return Array.from(document.querySelectorAll('.kxed-rating-star'), (star) => ({ lit: getComputedStyle(star).color !== empty, scaled: getComputedStyle(star).transform !== 'none', x: star.getBoundingClientRect().x }))
  })
const lit = async (page: Page) => (await stars(page)).map((star) => Number(star.lit)).join('')
const value = (page: Page) => page.evaluate(() => window.element<HTMLInputElement>('input:checked').value)

it('右方向键与下方向键把 3 分加到 4 分、5 分，点亮随之向高分延伸', async () => {
  await within(rating(), async (page) => {
    expect(await lit(page)).toBe('11100')
    await page.focus('#r-3')
    await page.keyboard.press('ArrowRight')
    expect(await value(page)).toBe('4')
    expect(await lit(page)).toBe('11110')
    await page.keyboard.press('ArrowDown')
    expect(await value(page)).toBe('5')
  })
})

it('清除后全部星熄灭，清除键仍排在最左', async () => {
  await within(rating(), async (page) => {
    const clear = defined(await page.locator('.kxed-rating-clear').boundingBox(), '清除键的布局盒')
    expect((await stars(page)).every((star) => star.x > clear.x)).toBeTruthy()
    await page.locator('.kxed-rating-clear').click()
    await page.mouse.move(500, 500)
    expect(await value(page)).toBe('0')
    expect(await lit(page)).toBe('00000')
  })
})

it('悬停任一半星：点亮到指针所在的一半，同一颗星的两半一起放大', async () => {
  await within(rating({ half: true, checked: 1 }), async (page) => {
    for (const [hovered, expected] of [
      ['2.5', '1111100000'],
      ['3', '1111110000'],
    ]) {
      await page.locator(`label[for="r-${hovered}"]`).hover()
      expect(await lit(page), hovered).toBe(expected)
      expect((await stars(page)).map((star) => Number(star.scaled)).join(''), hovered).toBe('0000110000')
    }
  })
})

it('从右到左时分值自右向左排列，左方向键与下方向键加分', async () => {
  await within(rating({ dir: 'rtl' }), async (page) => {
    const positions = (await stars(page)).map((star) => star.x)
    expect(positions).toStrictEqual([...positions].sort((a, b) => b - a))
    expect(defined(await page.locator('.kxed-rating-clear').boundingBox(), '清除键的布局盒').x > positions[0]).toBeTruthy()
    expect(await lit(page)).toBe('11100')
    await page.focus('#r-3')
    await page.keyboard.press('ArrowLeft')
    expect(await value(page)).toBe('4')
    await page.keyboard.press('ArrowDown')
    expect(await value(page)).toBe('5')
    expect(await lit(page)).toBe('11111')
  })
})
