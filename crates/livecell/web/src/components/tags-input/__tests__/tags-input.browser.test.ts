import { expect, it } from 'vite-plus/test'
import { useBrowser, value } from '#tests/within'

const within = useBrowser()

it('kxedTagsInput 用分隔符结束草稿，丢弃重复项并遵守数量上限', async () => {
  const body = `<input id="tags" x-data="kxedTagsInput({keys:['Enter', ','], separator:',', max:2, unique:true})" x-on:keydown="keydown($event)"><p id="events" x-data="{count:0}" x-on:input.document="count = count + 1" x-text="count"></p>`
  await within(body, async (page) => {
    await page.fill('#tags', 'rust')
    await page.keyboard.press('Enter')
    expect(await value(page, '#tags')).toBe('rust,')
    await page.keyboard.type('rust')
    await page.keyboard.press(',')
    expect(await value(page, '#tags')).toBe('rust,')
    await page.keyboard.type('go')
    await page.keyboard.press('Enter')
    expect(await value(page, '#tags')).toBe('rust,go')
  })
})

it('Safari 上结束输入法组字的那次回车不收 tag', async () => {
  const body = `<input aria-label="Tags" x-data="kxedTagsInput({keys:['Enter'], separator:','})" x-on:keydown="keydown($event)">`
  await within(body, async (page) => {
    const tags = page.getByRole('textbox', { name: 'Tags' })
    await tags.fill('rust')
    await tags.dispatchEvent('keydown', { key: 'Enter', keyCode: 229 })
    expect(await tags.inputValue()).toBe('rust')
  })
})

it('输入框失焦时 kxedTagsInput 接受草稿', async () => {
  const body = `<input id="tags" x-data="kxedTagsInput({keys:['Enter'], separator:','})" x-on:blur="blur($event)">`
  await within(body, async (page) => {
    await page.fill('#tags', 'rust')
    await page.locator('#tags').blur()
    expect(await value(page, '#tags')).toBe('rust,')
  })
})
