import { readFileSync } from 'node:fs'
import type { Browser, Page } from 'playwright-core'
import { installPageHelpers } from '#tests/page-helpers'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { expectReached, launchBrowser, openPage } from '#tests/real-browser'

type ProbeWindow = typeof window & { __dropped: string[]; __failed: string[] }

const css = (name: string) => readFileSync(ASSETS + name + '.css', 'utf8')
const sheets = ['tokens', 'tokens-components', 'livecell', 'motion', 'components', 'buttons', 'fileupload', 'imagewall']
const icon = '<svg viewBox="0 0 24 24" width="1em" height="1em"><path d="M4 4h16v16H4z"/></svg>'
const pixel = "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='320' height='90'%3E%3Crect width='320' height='90' fill='teal'/%3E%3C/svg%3E"
const events = ['selected', 'started', 'progress', 'completed', 'failed'].map((name) => `x-on:kxed:upload-${name}.dot.window="receive($event)"`).join(' ')
// 与服务端输出同结构的字段根：上传状态组件挂在根上，入口、条目和失败说明都在里面。
const root = (
  id: string,
  entry: string,
  flags: string,
  inner: string,
) => `<div id="${id}" class="kxed-file-upload" data-upload-entry="${entry}" ${flags} x-data="kxedUploadStatus({field:'field:${id}',preview:true})" x-bind:data-uploading="uploading" x-bind:data-failed="failed" data-failed-label="上传失败" data-too-large-label="文件过大" ${events}>${inner}
  <div class="kxed-upload-error" id="${id}-error" x-show="failed" x-cloak><span x-text="errorMessage"></span><button type="button" id="${id}-retry" x-on:click="retry()" x-show="retryable">重试</button><button type="button" id="${id}-dismiss" x-on:click="dismiss()">移除</button></div></div>`
const input = (id: string, attrs: string) => `<input data-livecell-upload="field:${id}" id="${id}-input" type="file" name="${id}" ${attrs}>`
const hint = '<span class="kxed-upload-hint"><span>支持 JPEG, PNG</span><span>单个不超过 5.0 MB</span><span>建议 1200 × 675 px</span><span>比例 16:9</span></span>'
const progress = '<div class="kxed-image-tile-progress" x-show="uploading" x-cloak><progress max="100" x-bind:value="progress"></progress><span x-text="progress + \'%\'"></span></div>'
const pending = `<ul class="kxed-image-wall-list kxed-upload-pending"><template x-for="item in items" x-bind:key="item.id"><li class="kxed-image-tile kxed-upload-pending-item"><img class="kxed-image-tile-local" x-show="item.url" x-bind:src="item.url" x-bind:alt="item.name">${progress}</li></template></ul>`
const tile = (token: string, extra: string) =>
  `<li class="kxed-image-tile" data-upload-token="${token}"><a class="kxed-image-tile-view" href="${pixel}" target="_blank"><img src="${pixel}" alt="a.png"></a><img class="kxed-image-tile-fresh" alt="" x-show="freshUrl($el)" x-cloak x-bind:src="freshUrl($el)">${extra}<div class="kxed-image-tile-actions"><button type="button" class="replace" x-on:click="pick()">换</button><button type="button">删</button></div></li>`
const add = (show: string) => `<button type="button" class="kxed-image-tile kxed-image-add" aria-label="上传图片" x-on:click="pick()" x-bind:disabled="uploading" ${show}>${icon}</button>`
const wall = (id: string, ratio: string, flags: string, tiles: string, addTile: string) => root(id, 'wall', flags, `${input(id, 'hidden accept="image/jpeg,image/png"')}<div class="kxed-image-wall" style="--kxed-tile-ratio:${ratio}" data-fit="cover">${tiles}${pending}${addTile}${hint}</div>`)

const body = `<main style="padding:16px"><div id="host" style="width:400px; display:grid; gap:24px">
  ${root('zone', 'dropzone', 'data-single', `<label class="kxed-file-dropzone" id="zone-box">${input('zone', 'accept="image/jpeg,image/png"')}<span class="kxed-file-dropzone-icon" id="idle" data-dropzone-icon="idle">${icon}</span><span class="kxed-file-dropzone-icon" id="reject" data-dropzone-icon="reject">${icon}</span><span class="kxed-file-dropzone-title" id="title">点击或拖入文件上传</span>${hint}</label>`)}
  ${root('doc', 'button', 'data-single', `<div class="kxed-file-trigger" id="doc-trigger">${input('doc', 'hidden accept=".pdf"')}<button type="button" class="kxed-button" id="doc-pick" x-on:click="pick()" x-bind:disabled="uploading">选择文件</button>${hint}</div><ul class="kxed-file-list kxed-upload-pending"><template x-for="item in items" x-bind:key="item.id"><li class="kxed-file-item kxed-upload-pending-item"><div class="kxed-file-info"><span class="kxed-file-name" x-text="item.name"></span><span class="kxed-file-meta" x-text="item.size"></span></div></li></template></ul>`)}
  ${wall('cover', '0.75', 'data-single', '', add(''))}
  ${wall('banner', '2.6288', 'data-single data-filled', `<ul class="kxed-image-wall-list">${tile('banners/in', progress)}</ul>`, '')}
  ${wall('photos', '1', '', `<ul class="kxed-image-wall-list">${tile('p/1', '')}${tile('p/2', '')}</ul>`, add(''))}
</div></main>`
// 落到 input 上的 change 在这里截住并记下文件数，测试不发真实上传请求。
const init = () => {
  ;(window as ProbeWindow).__dropped = []
  ;(window as ProbeWindow).__failed = []
  window.addEventListener(
    'change',
    (event) => {
      const target = event.target as HTMLInputElement
      ;(window as ProbeWindow).__dropped.push(target.id + ':' + window.defined(target.files).length)
      event.stopImmediatePropagation()
    },
    true,
  )
  window.addEventListener('kxed:upload.failed', (event) => {
    const { detail } = event as CustomEvent<{ field: string; reason: string }>
    ;(window as ProbeWindow).__failed.push(detail.field + ':' + detail.reason)
  })
}
let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

// 关掉过渡，读到的颜色和透明度就是状态的最终值。
const open = () => openPage(browser, body, { head: `<style>${sheets.map(css).join('\n')} * { transition: none !important; }</style>`, viewport: { width: 1280, height: 900 }, init })
const emit = (page: Page, name: string, detail: object) => page.evaluate(([type, payload]) => window.dispatchEvent(new CustomEvent('kxed:' + type, { detail: payload })), [name, detail] as const)
const box = (page: Page, selector: string) => page.evaluate((selector) => (({ x, y, width, height }) => ({ x, y, width: Math.round(width), height: Math.round(height) }))(window.element(selector).getBoundingClientRect()), selector)
const style = (page: Page, selector: string, name: keyof CSSStyleDeclaration) => page.evaluate(([selector, name]) => getComputedStyle(window.element(selector))[name], [selector, name] as const)
// 失败红边应有的颜色，按浏览器算出的写法给出。
const danger = (page: Page) =>
  page.evaluate(() => {
    const probe = document.createElement('i')
    probe.style.color = 'var(--kxed-danger)'
    document.body.append(probe)
    const { color } = getComputedStyle(probe)
    probe.remove()
    return color
  })
const png = { name: 'a.png', mimeType: 'image/png', buffer: Buffer.from('x') }
const drag = (page: Page, target: string, kind: string, files: [string, string][]) =>
  page.evaluate(
    ([target, kind, files]) => {
      const transfer = new DataTransfer()
      for (const [name, type] of files) transfer.items.add(new File(['x'], name, { type }))
      window.element(target).dispatchEvent(new DragEvent(kind, { bubbles: true, cancelable: true, dataTransfer: transfer }))
      const field = window.defined(window.element(target).closest('.kxed-file-upload'))
      return { accept: field.hasAttribute('data-accept'), reject: field.hasAttribute('data-reject'), dropped: (window as ProbeWindow).__dropped, failed: (window as ProbeWindow).__failed }
    },
    [target, kind, files] as const,
  )

it('拖放区居中排布，整块可点、可键盘聚焦，按 accept 显示接受或拒绝', async () => {
  const opened = await open()
  const { page } = opened
  try {
    for (const width of [400, 240]) {
      await page.evaluate((width) => (window.element('#host').style.width = width + 'px'), width)
      const zone = await box(page, '#zone-box')
      const centers = await page.evaluate(() =>
        ['#idle', '#title', '#zone-box .kxed-upload-hint'].map((id) => {
          const rect = window.element(id).getBoundingClientRect()
          const zone = window.element('#zone-box').getBoundingClientRect()
          return Math.abs(Math.round((rect.left + rect.right - zone.left - zone.right) / 2))
        }),
      )
      expect(zone.height >= 120 && zone.width === width, JSON.stringify({ width, zone })).toBeTruthy()
      expect(centers, `图标、主文案、提示居中；宽 ${width}`).toStrictEqual([0, 0, 0])
      expect((await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)) <= 0, `宽 ${width} 不溢出`).toBeTruthy()
    }
    expect([await style(page, '#zone-input', 'opacity'), await style(page, '#reject', 'display'), await style(page, '#zone-box', 'cursor')]).toStrictEqual(['0', 'none', 'pointer'])

    // 键盘：Tab 落在藏起来的 input 上，焦点环画在整块拖放区上，回车打开选择框。
    await page.keyboard.press('Tab')
    expect(await page.evaluate(() => window.defined(document.activeElement).id)).toBe('zone-input')
    expect(await style(page, '#zone-box', 'outlineStyle')).not.toBe('none')
    expect((await Promise.all([page.waitForEvent('filechooser'), page.keyboard.press('Enter')]))[0]).toBeTruthy()
    // 鼠标：子元素不接指针事件，点在提示的位置上实际落在 label 上。
    const spot = await box(page, '#zone-box .kxed-upload-hint')
    expect((await Promise.all([page.waitForEvent('filechooser'), page.mouse.click(spot.x + spot.width / 2, spot.y + spot.height / 2)]))[0]).toBeTruthy()

    const idle = await style(page, '#zone-box', 'backgroundColor')
    const accepted = await drag(page, '#title', 'dragenter', [['a.png', 'image/png']])
    expect(accepted.accept && !accepted.reject && (await style(page, '#zone-box', 'backgroundColor')) !== idle, JSON.stringify(accepted)).toBeTruthy()
    const rejected = await drag(page, '#title', 'dragover', [['a.pdf', 'application/pdf']])
    expect(rejected.reject && !rejected.accept, JSON.stringify(rejected)).toBeTruthy()
    expect([await page.isVisible('#reject'), await page.isVisible('#idle')]).toStrictEqual([true, false])
    expect(
      (
        await drag(page, '#title', 'dragover', [
          ['a.png', 'image/png'],
          ['b.png', 'image/png'],
        ])
      ).reject,
      '单文件字段拖入两个文件被拒',
    ).toBeTruthy()
    const left = await drag(page, '#title', 'dragleave', [])
    expect(!left.accept && !left.reject && (await style(page, '#zone-box', 'backgroundColor')) === idle, JSON.stringify(left)).toBeTruthy()

    const refused = await drag(page, '#title', 'drop', [['a.pdf', 'application/pdf']])
    expect([refused.dropped, refused.failed, refused.reject]).toStrictEqual([[], ['field:zone:unsupported'], false])
    expect(await page.textContent('#zone-error span')).toBe('上传失败')
    const dropped = await drag(page, '#title', 'drop', [['a.png', 'image/png']])
    expect([dropped.dropped, dropped.accept]).toStrictEqual([['zone-input:1'], false])

    // 上传中盖一层加载圈并且不再接拖放；禁用时同样不接。
    await emit(page, 'upload.started', { field: 'field:zone' })
    expect([await style(page, '#zone-box', 'pointerEvents'), await page.evaluate(() => getComputedStyle(window.element('#zone-box'), '::after').animationName)]).toStrictEqual(['none', 'kxed-spin'])
    expect(!(await drag(page, '#title', 'dragenter', [['a.png', 'image/png']])).accept, '上传中不接拖放').toBeTruthy()
    await emit(page, 'upload.completed', { field: 'field:zone', files: [] })
    await page.evaluate(() => (window.element<HTMLInputElement>('#zone-input').disabled = true))
    expect(await style(page, '#zone-box', 'cursor')).toBe('not-allowed')
    expect((await drag(page, '#title', 'drop', [['a.png', 'image/png']])).dropped).toStrictEqual(['zone-input:1'])
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('按钮入口由按钮打开选择框，选中的文件列成行，拖进字段区域同样接收', async () => {
  const opened = await open()
  const { page } = opened
  try {
    expect(await style(page, '#doc-input', 'display')).toBe('none')
    expect((await Promise.all([page.waitForEvent('filechooser'), page.click('#doc-pick')]))[0]).toBeTruthy()
    // 提示排在按钮右侧，同一行。
    const [pick, tip] = [await box(page, '#doc-pick'), await box(page, '#doc-trigger .kxed-upload-hint')]
    expect(tip.x >= pick.x + pick.width && tip.y < pick.y + pick.height, JSON.stringify({ pick, tip })).toBeTruthy()

    await emit(page, 'upload.selected', { field: 'field:doc', files: [] })
    expect(await page.locator('#doc .kxed-upload-pending-item').count()).toBe(0)
    await page.setInputFiles('#doc-input', { name: '合同.pdf', mimeType: 'application/pdf', buffer: Buffer.alloc(2048) })
    await page.evaluate(() => window.dispatchEvent(new CustomEvent('kxed:upload.selected', { detail: { field: 'field:doc', files: Array.from(window.defined(window.element<HTMLInputElement>('#doc-input').files)) } })))
    expect(await page.locator('#doc .kxed-upload-pending-item span').allTextContents()).toStrictEqual(['合同.pdf', '2.0 KB'])
    await emit(page, 'upload.started', { field: 'field:doc' })
    expect(await page.isDisabled('#doc-pick')).toBe(true)

    // 传输失败：行变红，原因写成文字，重试把同一批文件再交一次。
    await emit(page, 'upload.failed', { field: 'field:doc', message: '存储暂时不可用' })
    expect(await page.textContent('#doc-error span')).toBe('存储暂时不可用')
    expect(await style(page, '#doc .kxed-upload-pending-item', 'borderTopColor')).toBe(await danger(page))
    const before = (await page.evaluate(() => (window as ProbeWindow).__dropped)).length
    await page.click('#doc-retry')
    expect((await page.evaluate(() => (window as ProbeWindow).__dropped)).slice(before)).toStrictEqual(['doc-input:1'])
    await page.click('#doc-dismiss')
    await expectReached(page, '#doc-error', false)
    expect(await page.locator('#doc .kxed-upload-pending-item').count()).toBe(0)

    const over = await drag(page, '#doc-trigger .kxed-upload-hint', 'dragover', [['a.pdf', 'application/pdf']])
    expect(over.accept && (await style(page, '#doc-trigger', 'outlineStyle')) === 'dashed', JSON.stringify(over)).toBeTruthy()
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('图片墙的方块按比例定宽，加号、进度、失败和换图后的新图都在方块上', async () => {
  const opened = await open()
  const { page } = opened
  try {
    // 3:4 的方块宽 72 高 96；提示在方块右侧。容器窄到放不下时提示折到方块下方。
    const plus = await box(page, '#cover .kxed-image-add')
    expect([plus.width, plus.height]).toStrictEqual([72, 96])
    const side = await box(page, '#cover .kxed-upload-hint')
    expect(side.x >= plus.x + plus.width && side.y < plus.y + plus.height, JSON.stringify({ plus, side })).toBeTruthy()
    // 1041:396 的横幅宽 252；容器比它窄时等比缩小，不溢出。
    expect((({ width, height }) => [width, height])(await box(page, '#banner .kxed-image-tile'))).toStrictEqual([252, 96])
    await page.evaluate(() => (window.element('#host').style.width = '200px'))
    const narrow = await box(page, '#banner .kxed-image-tile')
    expect(narrow.width === 200 && Math.abs(narrow.height - 200 / 2.6288) <= 1, JSON.stringify(narrow)).toBeTruthy()
    const below = [await box(page, '#cover .kxed-image-add'), await box(page, '#cover .kxed-upload-hint')]
    expect(below[1].y >= below[0].y + below[0].height, JSON.stringify(below)).toBeTruthy()
    expect((await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)) <= 0).toBeTruthy()
    await page.evaluate(() => (window.element('#host').style.width = '400px'))

    // 单图、还没有图：点加号选图，选中后加号让位给那张图的方块，进度盖在方块上。
    expect((await Promise.all([page.waitForEvent('filechooser'), page.click('#cover .kxed-image-add')]))[0]).toBeTruthy()
    await page.setInputFiles('#cover-input', png)
    const select = (id: string) => page.evaluate((id) => window.dispatchEvent(new CustomEvent('kxed:upload.selected', { detail: { field: 'field:' + id, files: Array.from(window.defined(window.element<HTMLInputElement>('#' + id + '-input').files)) } })), id)
    await select('cover')
    expect([await page.isVisible('#cover .kxed-image-add'), await page.locator('#cover .kxed-upload-pending-item').count()]).toStrictEqual([false, 1])
    await expectReached(page, '#cover .kxed-image-tile-local', true)
    expect(await page.getAttribute('#cover .kxed-image-tile-local', 'src')).toMatch(/^data:image\/png/)
    await emit(page, 'upload.started', { field: 'field:cover' })
    await emit(page, 'upload.progress', { field: 'field:cover', percent: 40 })
    expect(await page.textContent('#cover .kxed-image-tile-progress span')).toBe('40%')
    // 失败：方块红边，原因写成文字，可以重试。
    await emit(page, 'upload.failed', { field: 'field:cover', message: '网络中断' })
    await expectReached(page, '#cover-retry', true)
    await expectReached(page, '#cover .kxed-image-tile-progress', false)
    expect(await page.textContent('#cover-error span')).toBe('网络中断')
    expect(await style(page, '#cover .kxed-upload-pending-item', 'borderTopColor')).toBe(await danger(page))

    // 单图、已有图：换图在原方块上进行，原图不动；成功后同一 token 的方块马上显示新图。
    await page.setInputFiles('#banner-input', png)
    await select('banner')
    await emit(page, 'upload.started', { field: 'field:banner' })
    await expectReached(page, '#banner .kxed-image-tile[data-upload-token] .kxed-image-tile-progress', true)
    expect([await page.isVisible('#banner .kxed-upload-pending-item'), await page.isVisible('#banner .kxed-image-tile-fresh')]).toStrictEqual([false, false])
    expect(await style(page, '#banner .kxed-image-tile-actions', 'display')).toBe('none')
    await emit(page, 'upload.completed', { field: 'field:banner', files: [{ token: 'banners/in' }] })
    await expectReached(page, '#banner .kxed-image-tile-fresh', true)
    expect(await page.getAttribute('#banner .kxed-image-tile-fresh', 'src')).toMatch(/^data:image\/png/)
    await expectReached(page, '#banner .kxed-image-tile[data-upload-token] .kxed-image-tile-progress', false)

    // 操作键悬停时出现；多图的加号排在最后，拖进字段区域时点亮。
    expect(await style(page, '#photos .kxed-image-tile-actions', 'opacity')).toBe('0')
    await page.hover('#photos .kxed-image-tile')
    expect(await style(page, '#photos .kxed-image-tile-actions', 'opacity')).toBe('1')
    const [last, more] = [await box(page, '#photos [data-upload-token="p/2"]'), await box(page, '#photos .kxed-image-add')]
    expect(more.x >= last.x + last.width && more.width === 96, JSON.stringify({ last, more })).toBeTruthy()
    const idle = await style(page, '#photos .kxed-image-add', 'backgroundColor')
    const over = await drag(page, '#photos .kxed-upload-hint', 'dragover', [['a.png', 'image/png']])
    expect(over.accept && (await style(page, '#photos .kxed-image-add', 'backgroundColor')) !== idle, JSON.stringify(over)).toBeTruthy()
    expect((await drag(page, '#photos .kxed-upload-hint', 'drop', [['a.png', 'image/png']])).dropped.slice(-1)).toStrictEqual(['photos-input:1'])
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('没有悬停的触屏上操作键一直可见', async () => {
  const context = await browser.newContext({ hasTouch: true, isMobile: true, viewport: { width: 390, height: 844 } })
  await installPageHelpers(context)
  const page = await context.newPage()
  try {
    await page.setContent(`<style>${sheets.map(css).join('\n')}</style><div class="kxed-file-upload"><div class="kxed-image-wall"><ul class="kxed-image-wall-list"><li class="kxed-image-tile"><div class="kxed-image-tile-actions" id="actions"><button type="button">删</button></div></li></ul></div></div>`)
    expect(await page.evaluate(() => matchMedia('(hover: none)').matches)).toBe(true)
    expect(await style(page, '#actions', 'opacity')).toBe('1')
  } finally {
    await context.close()
  }
})

it('平铺格撑满所在列，字段名在方块下方，提示只留给读屏，手机上两列', async () => {
  const cell = (id: string) =>
    `<div class="kxed-field"><label class="kxed-label" id="${id}-label">语言</label><div id="${id}" class="kxed-file-upload" data-upload-entry="wall" data-single data-upload-tile><div class="kxed-image-wall" style="--kxed-tile-ratio:2.6"><ul class="kxed-image-wall-list"><li class="kxed-image-tile" id="${id}-tile"><div class="kxed-image-tile-actions" id="${id}-actions"><button type="button">删</button></div></li></ul>${hint}</div></div></div>`
  const styles = [...sheets, 'field-shell', 'layouts', 'layout'].map(css).join('\n')
  const opened = await openPage(browser, `<div class="kxed-grid" id="grid" style="--kxed-cols:1;--kxed-cols-lg:5">${['a', 'b'].map(cell).join('')}</div>`, { head: `<style>${styles}</style>`, viewport: { width: 390, height: 800 } })
  try {
    const { page } = opened
    const [tile, label, column, actions] = [await box(page, '#a-tile'), await box(page, '#a-label'), await box(page, '#a'), await box(page, '#a-actions')]
    expect((await box(page, '#b-tile')).y).toBe(tile.y)
    expect(tile.width).toBe(column.width)
    expect(label.y).toBeGreaterThanOrEqual(tile.y + tile.height)
    expect(actions.y - tile.y).toBeLessThan(tile.height / 2)
    expect((await box(page, '#a .kxed-upload-hint')).width).toBe(1)
  } finally {
    await opened.close()
  }
})
