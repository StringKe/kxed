import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { nextFrame } from '#tests/real-browser'
import { useBrowser } from '#tests/within'

const within = useBrowser()

test('kxedSpoiler measures overflow after init', async () => {
  const body = `
    <div x-data="kxedSpoiler({open:false})"><div x-ref="body" style="max-height:20px;overflow:hidden"><p style="height:200px">long</p></div><button id="more" type="button" x-show="overflow || open" data-kxed-show-label="More" data-kxed-hide-label="Less" x-on:click="toggleSpoiler()" x-text="spoilerLabel($el)"></button></div>
    <div x-data="kxedSpoiler({open:false})"><div x-ref="body" style="max-height:200px;overflow:hidden"><p>short</p></div><button id="none" type="button" x-show="overflow || open">More</button></div>`
  await within(body, async (page) => {
    await nextFrame(page)
    assert.equal(await page.isVisible('#more'), true)
    assert.equal(await page.isVisible('#none'), false)
  })
})
