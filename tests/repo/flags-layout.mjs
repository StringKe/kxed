import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { launchBrowser, openPage } from '../../crates/livecell/web/tests/support/real-browser.ts'

const source = path => readFileSync(new URL('../../crates/' + path, import.meta.url), 'utf8')
const styles = ['tokens', 'tokens-components', 'livecell', 'components', 'layouts', 'surface', 'buttons', 'tables', 'block', 'table-view'].map(name =>
  source('livecell/assets/' + name + '.css'),
)
styles.push(source('plugins/src/settings/fly/flags/features.css'))
const body = '<div class="kxed-fly">' + readFileSync(0, 'utf8') + '</div>'
const browser = await launchBrowser()
try {
  const opened = await openPage(browser, body, { head: '<style>' + styles.join('\n') + '</style>' })
  const { page } = opened
  try {
    for (const font of [12, 14, 16, 18, 20]) {
      await page.evaluate(size => { document.documentElement.style.fontSize = size + 'px' }, font)
      for (const [name, checked] of [['c-billing', 'true'], ['e-billing', 'false']]) {
        const control = page.locator('[data-feature="' + name + '"] [role="switch"]')
        assert.equal(await control.getAttribute('aria-checked'), checked)
        await page.mouse.move(0, 0)
        for (const state of ['normal', 'hover', 'pressed']) {
          if (state === 'hover') await control.hover()
          if (state === 'pressed') await page.mouse.down()
          const { width, height } = await control.boundingBox()
          assert.equal(width, font * 2.375, [name, font, state, width].join(' '))
          assert.equal(height, font * 1.25, [name, font, state, height].join(' '))
        }
        await page.mouse.up()
      }
    }
    await page.evaluate(() => { document.documentElement.style.fontSize = '16px' })
    for (const width of [320, 1280]) {
      await page.setViewportSize({ width, height: 800 })
      const placed = await page.evaluate(() => {
        const rect = el => el.getBoundingClientRect()
        return {
          rows: [...document.querySelectorAll('.kxed-features-main')].map(row => {
            const identity = rect(row.querySelector('.kxed-features-identity'))
            const toggle = rect(row.querySelector('[role="switch"]'))
            return [rect(row).right - toggle.right, identity.left - rect(row).left, toggle.left - identity.right]
          }),
          groups: [...document.querySelectorAll('.kxed-features-group')].map(box => getComputedStyle(box).borderTopWidth),
          items: [...document.querySelectorAll('.kxed-features-item')].map(box => getComputedStyle(box).borderTopWidth),
          filled: new Set([...document.querySelectorAll('.kxed-features-group, .kxed-features-item')].map(box => getComputedStyle(box).backgroundColor)).size,
        }
      })
      assert.equal(placed.rows.length, 5)
      for (const [end, start, between] of placed.rows) {
        assert.ok(Math.abs(end) <= 1 && Math.abs(start) <= 1 && between >= 0, JSON.stringify({ width, placed }))
      }
      // 分类是灰底区块，不描边；开关是其中的白面板，只有这一层描边。
      assert.deepEqual(placed.groups, Array(3).fill('0px'))
      assert.deepEqual(placed.items, Array(5).fill('1px'))
      assert.equal(placed.filled, 2)
    }
    for (const width of [320, 375, 430, 540, 639, 640]) {
      await page.setViewportSize({ width, height: 800 })
      for (const length of [4, 20, 56, 100]) {
        const row = page.locator('[data-feature="c-billing"]')
        const fits = await row.evaluate((element, length) => {
          const key = element.querySelector('code')
          key.textContent = 'x'.repeat(length)
          const action = element.querySelector('.kxed-features-rollout button')
          const controls = [element, key, action, element.querySelector('[role="switch"]')]
          const geometry = controls.map(el => {
            const {x,y,width,height} = el.getBoundingClientRect()
            return [el.tagName, x, y, width, height, el.scrollWidth, el.clientWidth]
          })
          const ok = action.getBoundingClientRect().top >= key.getBoundingClientRect().bottom &&
            document.documentElement.scrollWidth <= innerWidth + 1 &&
            [element, key].every(item => item.scrollWidth <= item.clientWidth + 1) &&
            controls.every(item => {
              const r = item.getBoundingClientRect()
              return r.width > 0 && r.height > 0 && r.left >= 0 && r.right <= innerWidth + 1
            })
          return { ok, geometry }
        }, length)
        assert.ok(fits.ok, JSON.stringify({ width, length, fits }))
      }
    }
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
} finally {
  await browser.close()
}
