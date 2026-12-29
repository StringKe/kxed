import { expect, it } from 'vite-plus/test'
import { useBrowser } from '#tests/within'

const within = useBrowser()

// 与 SDUI 上传字段同构：待传行的进度条取条目名，原地换图的进度条取本次选中的全部文件名。
const body = `
  <div x-data="kxedUploadStatus({field: 'f'})" x-on:kxed:upload-selected.dot.window="receive($event)" x-on:kxed:upload-started.dot.window="receive($event)">
    <ul><template x-for="item in items" x-bind:key="item.id"><li><progress max="100" x-show="uploading" x-bind:aria-label="item.name"></progress></li></template></ul>
    <div x-show="uploading" x-cloak><progress max="100" x-bind:aria-label="fileNames()"></progress></div>
  </div>`

it('上传进度条以文件名为可访问名', async () => {
  await within(body, async (page) => {
    await page.evaluate(() => {
      const files = [new File(['a'], '合同.pdf'), new File(['b'], '照片.png')]
      for (const [name, detail] of [
        ['selected', { field: 'f', files }],
        ['started', { field: 'f' }],
      ] as const)
        window.dispatchEvent(new CustomEvent(`kxed:upload.${name}`, { detail }))
    })
    await page.getByRole('progressbar', { name: '合同.pdf', exact: true }).waitFor()
    await page.getByRole('progressbar', { name: '合同.pdf, 照片.png', exact: true }).waitFor()
    expect(await page.getByRole('progressbar').count()).toBe(3)
  })
})

it('开始与完成各播报一次文件名，进度不改写，失败清空', async () => {
  const region = `
    <div x-data="kxedUploadStatus({field: 'f'})" data-started-label="正在上传" data-completed-label="上传完成" x-on:kxed:upload-started.dot.window="receive($event)" x-on:kxed:upload-progress.dot.window="receive($event)" x-on:kxed:upload-completed.dot.window="receive($event)" x-on:kxed:upload-failed.dot.window="receive($event)">
      <span id="status" role="status" x-text="announcement"></span>
    </div>`
  await within(region, async (page) => {
    const emit = (name: string, detail: object) => page.evaluate(([type, payload]) => window.dispatchEvent(new CustomEvent('kxed:upload.' + type, { detail: payload })), [name, detail] as const)
    const files = [{ name: '合同.pdf' }, { name: '照片.png' }]
    expect(await page.textContent('#status')).toBe('')
    await emit('started', { field: 'f', files })
    await page.getByRole('status').getByText('正在上传 合同.pdf, 照片.png', { exact: true }).waitFor()
    await emit('progress', { field: 'f', percent: 40 })
    expect(await page.textContent('#status')).toBe('正在上传 合同.pdf, 照片.png')
    await emit('completed', { field: 'f', files })
    await page.getByRole('status').getByText('上传完成 合同.pdf, 照片.png', { exact: true }).waitFor()
    await emit('failed', { field: 'f' })
    await expect.poll(() => page.textContent('#status')).toBe('')
  })
})
