import { readFileSync } from 'node:fs'
import { expect, it } from 'vite-plus/test'
import { ASSETS } from '#tests/paths'
import { nextFrame } from '#tests/real-browser'
import { useBrowser } from '#tests/within'

const within = useBrowser()
const css = ['tokens.css', 'tokens-components.css', 'livecell.css', 'spoiler.css'].map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

it('按钮居中、14px、带箭头，展开后换文字并翻转箭头；截断处不淡出', async () => {
  // 与 SDUI Spoiler 的输出同构。
  const body = `
    <div id="host" style="width:400px"><div class="kxed-spoiler" style="--kxed-spoiler-max:60px" x-data="kxedSpoiler({open:false})">
      <div class="kxed-spoiler-body kxed-spoiler-clipped" x-ref="body" x-bind:class="{'kxed-spoiler-clipped': !open}"><p style="height:200px;background:#222">long</p></div>
      <button type="button" class="kxed-spoiler-toggle" aria-expanded="false" x-show="overflow || open" x-bind:aria-expanded="open ? 'true' : 'false'" x-on:click="toggleSpoiler()"><span id="label" data-kxed-show-label="More" data-kxed-hide-label="Less" x-text="spoilerLabel($el)">More</span><span aria-hidden="true"><svg viewBox="0 0 24 24"></svg></span></button>
    </div></div>`
  await within(
    body,
    async (page) => {
      const read = () =>
        page.evaluate(() => {
          const host = window.element('#host').getBoundingClientRect()
          const button = window.element('.kxed-spoiler-toggle')
          const box = button.getBoundingClientRect()
          const icon = window.element('.kxed-spoiler-toggle svg')
          return {
            text: button.textContent,
            offCenter: Math.abs(box.left + box.right - host.left - host.right) / 2,
            fontSize: getComputedStyle(button).fontSize,
            iconAfterText: icon.getBoundingClientRect().left >= window.element('#label').getBoundingClientRect().right,
            rotate: getComputedStyle(icon).rotate,
            mask: getComputedStyle(window.element('.kxed-spoiler-body')).maskImage,
          }
        })
      const closed = await read()
      expect(closed.offCenter).toBeLessThanOrEqual(0.5)
      expect(closed).toMatchObject({ text: 'More', fontSize: '14px', iconAfterText: true, rotate: 'none', mask: 'none' })
      await page.click('.kxed-spoiler-toggle')
      await page.waitForFunction(() => getComputedStyle(window.element('.kxed-spoiler-toggle svg')).rotate === '180deg')
      expect((await read()).text).toBe('Less')
    },
    { head: '<link rel="stylesheet" href="/spoiler.css">', files: { '/spoiler.css': { type: 'text/css', body: css } } },
  )
})

it('kxedSpoiler 初始化后量出是否溢出，只在溢出时显示按钮', async () => {
  const body = `
    <div x-data="kxedSpoiler({open:false})"><div x-ref="body" style="max-height:20px;overflow:hidden"><p style="height:200px">long</p></div><button id="more" type="button" x-show="overflow || open" data-kxed-show-label="More" data-kxed-hide-label="Less" x-on:click="toggleSpoiler()" x-text="spoilerLabel($el)"></button></div>
    <div x-data="kxedSpoiler({open:false})"><div x-ref="body" style="max-height:200px;overflow:hidden"><p>short</p></div><button id="none" type="button" x-show="overflow || open">More</button></div>`
  await within(body, async (page) => {
    await nextFrame(page)
    expect(await page.isVisible('#more')).toBe(true)
    expect(await page.isVisible('#none')).toBe(false)
  })
})
