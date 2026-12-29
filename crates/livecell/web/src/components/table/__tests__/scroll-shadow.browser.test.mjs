import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { nextFrame } from '#tests/real-browser'
import { useBrowser } from '#tests/within'

const within = useBrowser()

test('kxedScrollShadow measures overflow after init', async () => {
  const body = `<div id="scroll" style="width:100px;overflow:auto" x-data="kxedScrollShadow()" x-on:scroll.passive="sync($el)" x-bind:data-shadow-start="start" x-bind:data-shadow-end="end"><div style="width:400px">wide</div></div>`
  await within(body, async (page) => {
    assert.equal(await page.getAttribute('#scroll', 'data-shadow-end'), 'true')
    assert.equal(await page.getAttribute('#scroll', 'data-shadow-start'), null)
    await page.evaluate(() => (document.getElementById('scroll').scrollLeft = 300))
    await page.waitForFunction(() => document.getElementById('scroll').getAttribute('data-shadow-start') === 'true')
    assert.equal(await page.getAttribute('#scroll', 'data-shadow-end'), null)
  })
})

test('kxedScrollShadow re-measures when the content grows or shrinks without a scroll or window resize', async () => {
  const body = `<div id="scroll" style="width:100px;overflow:auto" x-data="kxedScrollShadow()" x-on:scroll.passive="sync($el)" x-bind:data-shadow-end="end"><div id="inner" style="width:400px">wide</div></div>`
  await within(body, async (page) => {
    assert.equal(await page.getAttribute('#scroll', 'data-shadow-end'), 'true')
    await page.evaluate(() => (document.getElementById('inner').style.width = '50px'))
    await page.waitForFunction(() => document.getElementById('scroll').getAttribute('data-shadow-end') === null)
    await page.evaluate(() => (document.getElementById('inner').style.width = '400px'))
    await page.waitForFunction(() => document.getElementById('scroll').getAttribute('data-shadow-end') === 'true')
  })
})

test('kxedScrollShadow marks only overflowing table containers, clears at the end and when the container widens to fit', async () => {
  const region = (id, width) =>
    `<div id="${id}" class="kxed-table-scroll" style="width:${width}px;overflow-x:auto" x-data="kxedScrollShadow()" x-on:scroll.passive="sync($el)" x-on:resize.window="sync($el)" x-bind:data-shadow-start="start" x-bind:data-shadow-end="end"><table style="width:600px"><tbody><tr><td>wide</td></tr></tbody></table></div>`
  await within(region('fit', 700) + region('wide', 240), async (page) => {
    const end = (id) => page.getAttribute(`#${id}`, 'data-shadow-end')
    await page.waitForFunction(() => document.getElementById('wide').getAttribute('data-shadow-end') === 'true')
    assert.equal(await end('fit'), null)
    await page.evaluate(() => (document.getElementById('wide').scrollLeft = document.getElementById('wide').scrollWidth))
    await page.waitForFunction(() => document.getElementById('wide').getAttribute('data-shadow-end') === null && document.getElementById('wide').getAttribute('data-shadow-start') === 'true')
    await page.evaluate(() => (document.getElementById('wide').scrollLeft = 0))
    await page.waitForFunction(() => document.getElementById('wide').getAttribute('data-shadow-end') === 'true')
    await page.evaluate(() => (document.getElementById('wide').style.width = '700px'))
    await page.waitForFunction(() => document.getElementById('wide').getAttribute('data-shadow-end') === null)
  })
})

const ACTIONS_TABLE = `
  <div id="region" style="width:200px;overflow:auto" x-data="kxedScrollShadow()" x-on:scroll.passive="sync($el)" x-bind:style="actions">
    <table style="min-width:600px"><thead><tr><th>Name</th><th id="end" data-kxed-actions-width style="position:sticky;inset-inline-end:calc(0px + var(--kxed-table-actions-width, 0px))">Total</th><th id="actions" data-kxed-table-actions style="position:sticky;inset-inline-end:calc(0px);width:max-content">Actions</th></tr></thead>
    <tbody><tr><td>a</td><td>1</td><td style="width:max-content"><button id="grow" type="button" style="width:60px">Edit</button></td></tr></tbody></table>
  </div>`

test('kxedScrollShadow writes the measured row actions width for end-fixed columns', async () => {
  await within(ACTIONS_TABLE, async (page) => {
    const offsets = () => page.evaluate(() => [document.getElementById('actions').getBoundingClientRect().width, parseFloat(getComputedStyle(document.getElementById('end')).insetInlineEnd)])
    await page.waitForFunction(() => getComputedStyle(document.getElementById('region')).getPropertyValue('--kxed-table-actions-width') !== '')
    const [width, inset] = await offsets()
    assert.ok(width >= 60, `actions column ${width}`)
    assert.ok(Math.abs(inset - width) < 0.5, `${inset} beside ${width}`)
    await page.evaluate(() => (document.getElementById('grow').style.width = '700px'))
    await page.waitForFunction(() => parseFloat(getComputedStyle(document.getElementById('end')).insetInlineEnd) >= 700)
    const [grown, moved] = await offsets()
    assert.ok(Math.abs(moved - grown) < 0.5, `${moved} beside ${grown}`)
    await page.evaluate((html) => window.Kxed.patchDomTree(document.getElementById('region'), html.replace('width:60px', 'width:700px')), ACTIONS_TABLE.trim())
    await nextFrame(page)
    const [morphed, kept] = await offsets()
    assert.ok(Math.abs(kept - morphed) < 0.5 && kept >= 700, `${kept} beside ${morphed} after morph`)
  })
})
