import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { useBrowser } from '#tests/within'

const within = useBrowser()

test('kxedUploadStatus follows only its own field through the runtime upload events', async () => {
  const body = `<div id="status" x-data="kxedUploadStatus({field:'field:avatar'})" x-on:kxed:upload-started.dot.window="receive($event)" x-on:kxed:upload-progress.dot.window="receive($event)" x-on:kxed:upload-completed.dot.window="receive($event)" x-on:kxed:upload-failed.dot.window="receive($event)" x-bind:data-failed="failed"><span id="progress" x-text="uploading ? progress + '%' : 'idle'"></span></div>`
  await within(body, async (page) => {
    const emit = (name, detail) => page.evaluate(([type, payload]) => window.dispatchEvent(new CustomEvent('kxed:' + type, { detail: payload })), [name, detail])
    await emit('upload.started', { field: 'field:avatar' })
    await emit('upload.progress', { field: 'field:avatar', percent: 40 })
    await emit('upload.progress', { field: 'field:other', percent: 90 })
    assert.equal(await page.textContent('#progress'), '40%')
    await emit('upload.failed', { field: 'field:avatar' })
    assert.equal(await page.textContent('#progress'), 'idle')
    assert.equal(await page.getAttribute('#status', 'data-failed'), 'true')
  })
})
