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

it('开始与完成各播报一次文件名，进度不播报，失败念出原因', async () => {
  const field = `<div x-data="kxedUploadStatus({field: 'f'})" data-started-label="正在上传" data-completed-label="上传完成" data-failed-label="上传失败" x-on:kxed:upload-started.dot.window="receive($event)" x-on:kxed:upload-progress.dot.window="receive($event)" x-on:kxed:upload-completed.dot.window="receive($event)" x-on:kxed:upload-failed.dot.window="receive($event)"></div>`
  await within(field, async (page) => {
    const emit = (name: string, detail: object) => page.evaluate(([type, payload]) => window.dispatchEvent(new CustomEvent('kxed:upload.' + type, { detail: payload })), [name, detail] as const)
    const lines = (level: string) => page.locator(`#kxed-announce-${level} > *`).allTextContents()
    const files = [{ name: '合同.pdf' }, { name: '照片.png' }]
    await emit('started', { field: 'f', files })
    await emit('progress', { field: 'f', percent: 40 })
    await emit('completed', { field: 'f', files })
    expect(await lines('polite')).toStrictEqual(['正在上传 合同.pdf, 照片.png', '上传完成 合同.pdf, 照片.png'])
    await emit('failed', { field: 'f' })
    expect(await lines('assertive')).toStrictEqual(['上传失败'])
  })
})
