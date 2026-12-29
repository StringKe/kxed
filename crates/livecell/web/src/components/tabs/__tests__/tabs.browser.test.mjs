import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const css = ['tokens.css', 'tokens-components.css', 'livecell.css', 'input.css', 'field-shell.css', 'components.css', 'layouts.css', 'surface.css', 'tabs.css'].map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

// 与 SDUI Tabs 的输出同构。
const tab = (id, index) =>
  `<button id="${id}-tab-${index}" class="kxed-tab" type="button" role="tab" aria-selected="${index === 0}" aria-controls="${id}-panel-${index}" tabindex="${index === 0 ? 0 : -1}" x-bind:aria-selected="active === ${index}" x-bind:tabindex="active === ${index} ? 0 : -1" x-on:click="activate(${index})">Language ${index}</button>`
const panel = (id, index, body) => `<div id="${id}-panel-${index}" class="kxed-tab-panel" role="tabpanel" aria-labelledby="${id}-tab-${index}" x-cloak x-show="active === ${index}">${body}</div>`
const label = (hidden) => (index) => `<div class="kxed-field" data-livecell-field="f${index}"><label class="kxed-label${hidden ? ' kxed-sr-only' : ''}" for="f${index}">Banner</label><input id="f${index}" class="kxed-input"></div>`
const tabs = (id, { look = '', surface = 'auto', size = 'sm', count = 3, body = () => '<p>Body</p>' } = {}) => {
  const all = Array.from({ length: count }, (_, index) => index)
  return `<div id="${id}" class="kxed-tabs${look}" data-kxed-surface="${surface}" x-data="kxedTabs({active: 0})"><div id="${id}-list" class="kxed-tab-list" role="tablist" data-livecell-tabs data-kxed-size="${size}">${all.map((index) => tab(id, index)).join('')}</div>${all.map((index) => panel(id, index, body(index))).join('')}</div>`
}
const compact = { look: ' kxed-tabs-compact', surface: 'plain', size: 'xs' }

async function within(html, run) {
  const opened = await openPage(browser, html, { head: '<link rel="stylesheet" href="/tabs.css">', files: { '/tabs.css': { type: 'text/css', body: css } } })
  try {
    await run(opened.page)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
}

const styles = (page, selector, ...names) =>
  page.evaluate(
    ([selector, names]) => {
      const style = getComputedStyle(document.querySelector(selector))
      return names.map((name) => style.getPropertyValue(name))
    },
    [selector, names],
  )
const token = (page, name, property) =>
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

test('a click switches the panel of its own strip only', async () => {
  await within(tabs('outer', { body: (index) => (index === 1 ? tabs('inner') : '<p>Body</p>') }), async (page) => {
    await page.click('#outer-tab-1')
    await page.locator('#inner').waitFor({ state: 'visible' })
    await page.click('#inner-tab-2')
    await page.locator('#inner-panel-2').waitFor({ state: 'visible' })
    assert.equal(await page.isVisible('#outer-panel-1'), true)
    assert.equal(await page.isVisible('#outer-panel-0'), false)
    assert.equal(await page.isVisible('#inner-panel-0'), false)
    assert.deepEqual(await page.locator('#outer-list [role=tab]').evaluateAll((all) => all.map((el) => [el.getAttribute('aria-selected'), el.tabIndex])), [
      ['false', -1],
      ['true', 0],
      ['false', -1],
    ])
  })
})

test('left and right move the focus along the reading direction and Enter switches', async () => {
  for (const [dir, forward, back] of [
    ['ltr', 'ArrowRight', 'ArrowLeft'],
    ['rtl', 'ArrowLeft', 'ArrowRight'],
  ])
    await within(`<div dir="${dir}">${tabs('t')}</div>`, async (page) => {
      await page.focus('#t-tab-0')
      const seen = []
      for (const key of [forward, forward, forward, back]) {
        await page.keyboard.press(key)
        seen.push(await page.evaluate(() => document.activeElement.id))
      }
      assert.deepEqual(seen, ['t-tab-1', 't-tab-2', 't-tab-0', 't-tab-2'], dir)
      assert.equal(await page.isVisible('#t-panel-0'), true)
      await page.keyboard.press('Enter')
      await page.locator('#t-panel-2').waitFor({ state: 'visible' })
      assert.equal(await page.getAttribute('#t-tab-2', 'aria-selected'), 'true')
    })
})

test('hidden child labels of localized tabs take no room but still name the control', async () => {
  await within(`${tabs('hidden', { ...compact, body: label(true) })}<div id="shown-host">${tabs('shown', { ...compact, body: (index) => label(false)(index + 10) })}</div>`, async (page) => {
    const height = (id) => page.evaluate((id) => document.getElementById(id).getBoundingClientRect().height, id)
    assert.equal(await height('hidden-panel-0'), await height('f0'))
    assert.ok((await height('shown-panel-0')) > (await height('f10')))
    assert.equal(await page.getByRole('textbox', { name: 'Banner' }).count(), 2)
    await page.click('#hidden-tab-1')
    await page.locator('#f1').waitFor({ state: 'visible' })
    assert.equal(await height('hidden-panel-1'), await height('f1'))
  })
})

test('the compact strip is a pill as wide as its tabs and scrolls instead of wrapping', async () => {
  await within(`<div style="width:600px">${tabs('wide', compact)}</div><div style="width:160px">${tabs('narrow', { ...compact, count: 6 })}</div>`, async (page) => {
    const box = (id) =>
      page.evaluate((id) => {
        const list = document.getElementById(id)
        return { width: list.offsetWidth, height: list.offsetHeight, scrolls: list.scrollWidth > list.clientWidth }
      }, id)
    const [wide, narrow] = [await box('wide-list'), await box('narrow-list')]
    assert.ok(wide.width < 600 && !wide.scrolls)
    assert.deepEqual({ width: narrow.width, scrolls: narrow.scrolls }, { width: 160, scrolls: true })
    assert.equal(await page.evaluate(() => new Set(Array.from(document.querySelectorAll('#narrow-list .kxed-tab'), (el) => el.offsetTop)).size), 1)
    assert.deepEqual(await styles(page, '#wide-list', 'background-color', 'box-shadow'), [await token(page, '--kxed-segmented-bg', 'background-color'), 'none'])
    assert.deepEqual(await styles(page, '#wide-tab-0', 'background-color', 'border-bottom-width', 'box-shadow'), [await token(page, '--kxed-segmented-thumb', 'background-color'), '0px', await token(page, '--kxed-shadow-xs', 'box-shadow')])
  })
})

test('contained tabs frame the strip and the panel wherever they are nested', async () => {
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
      assert.deepEqual(await styles(page, `#${id}`, 'padding', 'row-gap', 'border-top-width', 'border-top-color', 'overflow'), ['0px', '0px', '1px', divider, 'visible'], id)
      assert.deepEqual(await styles(page, `#${id}-panel-0`, 'padding'), [inset], id)
    }
    const flush = await page.evaluate(() => document.getElementById('nested').clientWidth === document.getElementById('nested-list').offsetWidth)
    assert.equal(flush, true)
  })
})
