import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { useBrowser, value } from '#tests/within'

const within = useBrowser()

test('kxedTagsInput closes the draft with the separator, drops duplicates and respects the maximum', async () => {
  const body = `<input id="tags" x-data="kxedTagsInput({keys:['Enter', ','], separator:',', max:2, unique:true})" x-on:keydown="keydown($event)"><p id="events" x-data="{count:0}" x-on:input.document="count = count + 1" x-text="count"></p>`
  await within(body, async (page) => {
    await page.fill('#tags', 'rust')
    await page.keyboard.press('Enter')
    assert.equal(await value(page, '#tags'), 'rust,')
    await page.keyboard.type('rust')
    await page.keyboard.press(',')
    assert.equal(await value(page, '#tags'), 'rust,')
    await page.keyboard.type('go')
    await page.keyboard.press('Enter')
    assert.equal(await value(page, '#tags'), 'rust,go')
  })
})

test('kxedTagsInput accepts the draft when the input loses focus', async () => {
  const body = `<input id="tags" x-data="kxedTagsInput({keys:['Enter'], separator:','})" x-on:blur="blur($event)">`
  await within(body, async (page) => {
    await page.fill('#tags', 'rust')
    await page.locator('#tags').blur()
    assert.equal(await value(page, '#tags'), 'rust,')
  })
})
