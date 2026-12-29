import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { useBrowser, value } from '#tests/within'

const within = useBrowser()

test('kxedMarkdown wraps the selection and emits a bubbling input', async () => {
  const body = `
    <div x-data="kxedMarkdown()"><button id="bold" type="button" data-kxed-md-before="**" data-kxed-md-after="**" data-kxed-md-mode="wrap" x-on:mousedown.prevent="" x-on:click="insert($event)">B</button><button id="quote" type="button" data-kxed-md-before="> " data-kxed-md-after="" data-kxed-md-mode="line" x-on:click="insert($event)">Q</button><textarea id="md" x-ref="mdEditor">hello world</textarea></div>
    <p id="inputs" x-data="{seen:''}" x-on:input.document="seen = seen + $event.target.id + ' '" x-text="seen"></p>`
  await within(body, async (page) => {
    await page.evaluate(() => document.getElementById('md').setSelectionRange(0, 5))
    await page.click('#bold')
    assert.equal(await value(page, '#md'), '**hello** world')
    await page.click('#quote')
    assert.equal(await value(page, '#md'), '> **hello** world')
    assert.equal(await page.textContent('#inputs'), 'md md ')
  })
})
