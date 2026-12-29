import { expect, it } from 'vite-plus/test'
import { nextFrame } from '#tests/real-browser'
import { useBrowser } from '#tests/within'

const within = useBrowser()

it('kxedScrollShadow 初始化后量出溢出方向', async () => {
  const body = `<div id="scroll" style="width:100px;overflow:auto" x-data="kxedScrollShadow()" x-on:scroll.passive="sync($el)" x-bind:data-shadow-start="start" x-bind:data-shadow-end="end"><div style="width:400px">wide</div></div>`
  await within(body, async (page) => {
    expect(await page.getAttribute('#scroll', 'data-shadow-end')).toBe('true')
    expect(await page.getAttribute('#scroll', 'data-shadow-start')).toBe(null)
    await page.evaluate(() => (document.getElementById('scroll').scrollLeft = 300))
    await page.waitForFunction(() => document.getElementById('scroll').getAttribute('data-shadow-start') === 'true')
    expect(await page.getAttribute('#scroll', 'data-shadow-end')).toBe(null)
  })
})

it('kxedScrollShadow 在内容变宽或变窄时重新测量，不依赖滚动或窗口缩放', async () => {
  const body = `<div id="scroll" style="width:100px;overflow:auto" x-data="kxedScrollShadow()" x-on:scroll.passive="sync($el)" x-bind:data-shadow-end="end"><div id="inner" style="width:400px">wide</div></div>`
  await within(body, async (page) => {
    expect(await page.getAttribute('#scroll', 'data-shadow-end')).toBe('true')
    await page.evaluate(() => (document.getElementById('inner').style.width = '50px'))
    await page.waitForFunction(() => document.getElementById('scroll').getAttribute('data-shadow-end') === null)
    await page.evaluate(() => (document.getElementById('inner').style.width = '400px'))
    await page.waitForFunction(() => document.getElementById('scroll').getAttribute('data-shadow-end') === 'true')
  })
})

it('kxedScrollShadow 只标记溢出的表格容器，滚到末尾或容器宽到放得下时清除', async () => {
  const region = (id, width) =>
    `<div id="${id}" class="kxed-table-scroll" style="width:${width}px;overflow-x:auto" x-data="kxedScrollShadow()" x-on:scroll.passive="sync($el)" x-on:resize.window="sync($el)" x-bind:data-shadow-start="start" x-bind:data-shadow-end="end"><table style="width:600px"><tbody><tr><td>wide</td></tr></tbody></table></div>`
  await within(region('fit', 700) + region('wide', 240), async (page) => {
    const end = (id) => page.getAttribute(`#${id}`, 'data-shadow-end')
    await page.waitForFunction(() => document.getElementById('wide').getAttribute('data-shadow-end') === 'true')
    expect(await end('fit')).toBe(null)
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

it('kxedScrollShadow 把量出的行操作列宽度写给末端固定列', async () => {
  await within(ACTIONS_TABLE, async (page) => {
    const offsets = () => page.evaluate(() => [document.getElementById('actions').getBoundingClientRect().width, parseFloat(getComputedStyle(document.getElementById('end')).insetInlineEnd)])
    await page.waitForFunction(() => getComputedStyle(document.getElementById('region')).getPropertyValue('--kxed-table-actions-width') !== '')
    const [width, inset] = await offsets()
    expect(width >= 60, `操作列宽 ${width}`).toBeTruthy()
    expect(Math.abs(inset - width) < 0.5, `偏移 ${inset}，操作列宽 ${width}`).toBeTruthy()
    await page.evaluate(() => (document.getElementById('grow').style.width = '700px'))
    await page.waitForFunction(() => parseFloat(getComputedStyle(document.getElementById('end')).insetInlineEnd) >= 700)
    const [grown, moved] = await offsets()
    expect(Math.abs(moved - grown) < 0.5, `偏移 ${moved}，操作列宽 ${grown}`).toBeTruthy()
    await page.evaluate((html) => window.Kxed.patchDomTree(document.getElementById('region'), html.replace('width:60px', 'width:700px')), ACTIONS_TABLE.trim())
    await nextFrame(page)
    const [morphed, kept] = await offsets()
    expect(Math.abs(kept - morphed) < 0.5 && kept >= 700, `morph 后偏移 ${kept}，操作列宽 ${morphed}`).toBeTruthy()
  })
})
