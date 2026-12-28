import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const head = `${['tokens', 'tokens-components', 'livecell', 'rating'].map((name) => `<style>${readFileSync(ASSETS + name + '.css', 'utf8')}</style>`).join('')}<style>*{transition:none!important}</style>`

// 与 Rating 字段的输出同构：清除键在最前，分值从低到高，半星模式下每颗星先半星后整星。
function rating({ half = false, checked = 3, dir = 'ltr' } = {}) {
  const option = (value, label) => `<input class="kxed-sr-only kxed-rating-input" type="radio" name="r" id="r-${value}" value="${value}"${value === checked ? ' checked' : ''}><label class="${label}" for="r-${value}"><svg viewBox="0 0 24 24" fill="currentColor"><path d="M4 4h16v16H4z"/></svg></label>`
  const values = Array.from({ length: half ? 10 : 5 }, (_, i) => (i + 1) / (half ? 2 : 1))
  const stars = values.map((value) => option(value, `kxed-rating-star${Number.isInteger(value) ? '' : ' kxed-rating-star-half'}`))
  return `<div dir="${dir}"><div class="kxed-rating" role="radiogroup"${half ? ' data-kxed-half' : ''}>${option(0, 'kxed-rating-clear')}${stars.join('')}</div></div>`
}

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(body, run) {
  const opened = await openPage(browser, body, { head, runtime: false })
  try {
    await run(opened.page)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
}

// 按分值顺序读每颗星：是否点亮、是否放大、左缘位置。
const stars = (page) =>
  page.evaluate(() => {
    const empty = getComputedStyle(document.querySelector('.kxed-rating-clear')).color
    return Array.from(document.querySelectorAll('.kxed-rating-star'), (star) => ({ lit: getComputedStyle(star).color !== empty, scaled: getComputedStyle(star).transform !== 'none', x: star.getBoundingClientRect().x }))
  })
const lit = async (page) => (await stars(page)).map((star) => Number(star.lit)).join('')
const value = (page) => page.evaluate(() => document.querySelector('input:checked').value)

test('右方向键与下方向键把 3 分加到 4 分、5 分，点亮随之向高分延伸', async () => {
  await within(rating(), async (page) => {
    assert.equal(await lit(page), '11100')
    await page.focus('#r-3')
    await page.keyboard.press('ArrowRight')
    assert.equal(await value(page), '4')
    assert.equal(await lit(page), '11110')
    await page.keyboard.press('ArrowDown')
    assert.equal(await value(page), '5')
  })
})

test('清除后全部星熄灭，清除键仍排在最左', async () => {
  await within(rating(), async (page) => {
    const clear = await page.locator('.kxed-rating-clear').boundingBox()
    assert.ok((await stars(page)).every((star) => star.x > clear.x))
    await page.locator('.kxed-rating-clear').click()
    await page.mouse.move(500, 500)
    assert.equal(await value(page), '0')
    assert.equal(await lit(page), '00000')
  })
})

test('悬停任一半星：点亮到指针所在的一半，同一颗星的两半一起放大', async () => {
  await within(rating({ half: true, checked: 1 }), async (page) => {
    for (const [hovered, expected] of [
      ['2.5', '1111100000'],
      ['3', '1111110000'],
    ]) {
      await page.locator(`label[for="r-${hovered}"]`).hover()
      assert.equal(await lit(page), expected, hovered)
      assert.equal((await stars(page)).map((star) => Number(star.scaled)).join(''), '0000110000', hovered)
    }
  })
})

test('从右到左时分值自右向左排列，左方向键与下方向键加分', async () => {
  await within(rating({ dir: 'rtl' }), async (page) => {
    const positions = (await stars(page)).map((star) => star.x)
    assert.deepEqual(
      positions,
      [...positions].sort((a, b) => b - a),
    )
    assert.ok((await page.locator('.kxed-rating-clear').boundingBox()).x > positions[0])
    assert.equal(await lit(page), '11100')
    await page.focus('#r-3')
    await page.keyboard.press('ArrowLeft')
    assert.equal(await value(page), '4')
    await page.keyboard.press('ArrowDown')
    assert.equal(await value(page), '5')
    assert.equal(await lit(page), '11111')
  })
})
