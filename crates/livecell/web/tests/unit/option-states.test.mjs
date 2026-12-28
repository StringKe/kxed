import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

const css = (name) => readFileSync(new URL(`../../../assets/${name}.css`, import.meta.url), 'utf8')
const sheets = ['tokens', 'tokens-components', 'motion', 'livecell', 'components', 'collections', 'choice', 'pickers', 'select-dropdown', 'tree']
let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const check = '<span class="kxed-select-option-check" data-checked="true"></span>'
const row = (id, attrs) => `<li class="kxed-tree-item" id="${id}" role="treeitem" tabindex="0" ${attrs}><div class="kxed-tree-row">项</div></li>`
const body = `
  <div class="kxed-select-panel">
    <button class="kxed-select-option" id="plain" aria-selected="false">甲</button>
    <button class="kxed-select-option" id="single" aria-selected="true">乙</button>
    <button class="kxed-select-option" id="multi" aria-selected="true">${check}丙</button>
    <button class="kxed-select-option" id="described" aria-selected="false">庚<span class="kxed-option-description">说明</span></button>
    <button class="kxed-select-option" id="off" aria-selected="false" disabled>辛</button>
  </div>
  <ul class="kxed-picker-list">
    <li class="kxed-picker-option" id="picked" aria-selected="true">丁</li>
    <li class="kxed-picker-option" id="trail" data-kxed-expanded="">戊</li>
    <li class="kxed-picker-option" id="current" data-kxed-active="">己</li>
    <li class="kxed-picker-option" id="gone" aria-disabled="true">壬</li>
  </ul>
  <div class="kxed-tree-select-panel"><ul class="kxed-tree kxed-tree-list">${row('node', 'aria-selected="true"')}${row('locked', 'aria-disabled="true"')}</ul></div>`

const schemes = {
  light: { primary: 'rgb(34, 139, 230)', trail: 'rgb(241, 243, 245)' },
  dark: { primary: 'rgb(25, 113, 194)', trail: 'rgb(66, 66, 66)' },
}

test.each(Object.keys(schemes))('下拉选项（%s）：选中只画勾不铺底，键盘当前项主色实心白字且不被悬停盖掉，禁用项悬停不换底', async (scheme) => {
  const opened = await openPage(browser, body, { head: `<style>${sheets.map(css).join('\n')}</style>` })
  try {
    const { page } = opened
    await page.emulateMedia({ reducedMotion: 'reduce', colorScheme: scheme })
    const paint = (selector) =>
      page.locator(selector).evaluate((el) => {
        const style = getComputedStyle(el)
        const after = getComputedStyle(el, '::after')
        return { background: style.backgroundColor, color: style.color, weight: style.fontWeight, check: after.content !== 'none' }
      })
    const clear = 'rgba(0, 0, 0, 0)'
    const plain = await paint('#plain')
    for (const selector of ['#single', '#picked', '#node > .kxed-tree-row']) {
      const selected = await paint(selector)
      assert.equal(selected.background, clear, selector)
      assert.equal(selected.weight, '400', selector)
      assert.ok(selected.check, selector)
    }
    assert.equal((await paint('#single')).color, plain.color)
    assert.equal((await paint('#multi')).check, false, '多选靠行首复选框，行尾不画勾')
    assert.equal((await paint('#trail')).background, schemes[scheme].trail)
    // 浮层底是 --kxed-surface-elevated：展开项与悬停项都不能和它同色。
    const surface = await page.evaluate(() => {
      const probe = document.body.appendChild(document.createElement('div'))
      probe.style.background = 'var(--kxed-surface-elevated)'
      return getComputedStyle(probe).backgroundColor
    })
    assert.notEqual((await paint('#trail')).background, surface)
    await page.hover('#plain')
    assert.notEqual((await paint('#plain')).background, surface)
    for (const selector of ['#off', '#gone', '#locked > .kxed-tree-row']) {
      await page.hover(selector)
      assert.equal((await paint(selector)).background, clear, selector)
    }

    const filled = { background: schemes[scheme].primary, color: 'rgb(255, 255, 255)' }
    const highlighted = async (selector) => {
      const { background, color } = await paint(selector)
      assert.deepEqual({ background, color }, filled, selector)
    }
    await highlighted('#current')
    await page.hover('#current')
    await highlighted('#current')
    await page.locator('#plain').focus()
    await page.keyboard.press('Tab')
    await highlighted('#single')
    await page.keyboard.press('Tab')
    await highlighted('#multi')
    assert.equal(await page.locator('#multi > span').evaluate((el) => getComputedStyle(el).borderColor), filled.color)
    await page.keyboard.press('Tab')
    await highlighted('#described')
    assert.equal((await paint('#described > .kxed-option-description')).color, filled.color)
    await page.keyboard.press('Tab')
    await highlighted('#node > .kxed-tree-row')
    await page.hover('#node > .kxed-tree-row')
    await highlighted('#node > .kxed-tree-row')
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
