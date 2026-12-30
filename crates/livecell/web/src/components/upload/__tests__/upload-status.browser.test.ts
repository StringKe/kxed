import { expect, it } from 'vite-plus/test'
import { useBrowser } from '#tests/within'

const within = useBrowser()

it('kxedUploadStatus 只跟随自己字段的运行时上传事件', async () => {
  const body = `<div id="status" x-data="kxedUploadStatus({field:'field:avatar'})" x-on:kxed:upload-started.dot.window="receive($event)" x-on:kxed:upload-progress.dot.window="receive($event)" x-on:kxed:upload-completed.dot.window="receive($event)" x-on:kxed:upload-failed.dot.window="receive($event)" x-bind:data-failed="failed"><span id="progress" x-text="uploading ? progress + '%' : 'idle'"></span></div>`
  await within(body, async (page) => {
    const emit = (name: string, detail: object) => page.evaluate(([type, payload]) => window.dispatchEvent(new CustomEvent('kxed:' + type, { detail: payload })), [name, detail] as const)
    await emit('upload.started', { field: 'field:avatar' })
    await emit('upload.progress', { field: 'field:avatar', percent: 40 })
    await emit('upload.progress', { field: 'field:other', percent: 90 })
    expect(await page.textContent('#progress')).toBe('40%')
    await emit('upload.failed', { field: 'field:avatar' })
    expect(await page.textContent('#progress')).toBe('idle')
    expect(await page.getAttribute('#status', 'data-failed')).toBe('true')
  })
})

it('上传中状态行挂上 data-kxed-pending，传完或传失败后摘掉', async () => {
  const body = `<div x-data="kxedUploadStatus({field:'f'})" x-on:kxed:upload-started.dot.window="receive($event)" x-on:kxed:upload-completed.dot.window="receive($event)" x-on:kxed:upload-failed.dot.window="receive($event)"><div id="busy" tabindex="-1" x-show="uploading" x-bind:data-kxed-pending="uploading">uploading</div></div>`
  await within(body, async (page) => {
    const emit = (name: string, detail: object) => page.evaluate(([type, payload]) => window.dispatchEvent(new CustomEvent('kxed:' + type, { detail: payload })), [name, detail] as const)
    const pending = () => page.locator('#busy[data-kxed-pending]').count()
    expect(await pending()).toBe(0)
    await emit('upload.started', { field: 'f' })
    expect(await pending()).toBe(1)
    await emit('upload.completed', { field: 'f' })
    expect(await pending()).toBe(0)
    await emit('upload.started', { field: 'f' })
    await emit('upload.failed', { field: 'f' })
    expect(await pending()).toBe(0)
  })
})
