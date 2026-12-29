import { expect, it } from 'vite-plus/test'
import { nextFrame } from '#tests/real-browser'
import { useBrowser } from '#tests/within'

const within = useBrowser()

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
