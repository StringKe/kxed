import { expect, it } from 'vite-plus/test'
import { useBrowser, value } from '#tests/within'

const within = useBrowser()

it('kxedMarkdown 包裹选中内容，并派发冒泡的 input 事件', async () => {
  const body = `
    <div x-data="kxedMarkdown()"><button id="bold" type="button" data-kxed-md-before="**" data-kxed-md-after="**" data-kxed-md-mode="wrap" x-on:mousedown.prevent="" x-on:click="insert($event)">B</button><button id="quote" type="button" data-kxed-md-before="> " data-kxed-md-after="" data-kxed-md-mode="line" x-on:click="insert($event)">Q</button><textarea id="md" x-ref="mdEditor">hello world</textarea></div>
    <p id="inputs" x-data="{seen:''}" x-on:input.document="seen = seen + $event.target.id + ' '" x-text="seen"></p>`
  await within(body, async (page) => {
    await page.evaluate(() => window.element<HTMLTextAreaElement>('#md').setSelectionRange(0, 5))
    await page.click('#bold')
    expect(await value(page, '#md')).toBe('**hello** world')
    await page.click('#quote')
    expect(await value(page, '#md')).toBe('> **hello** world')
    expect(await page.textContent('#inputs')).toBe('md md ')
  })
})
