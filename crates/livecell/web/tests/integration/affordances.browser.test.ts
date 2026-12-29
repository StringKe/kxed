import type { Browser, Page } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage, type OpenPageOptions } from '#tests/real-browser'

type ProbeWindow = typeof window & {
  __copied: string
  __execCopied: string | null
  __copyResult: string
  __clicks: { bg: number; modal: number }
  __hits: Record<string, number>
}

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(body: string, run: (page: Page) => Promise<void>, options?: OpenPageOptions) {
  const opened = await openPage(browser, body, options)
  try {
    await run(opened.page)
    return await opened.failures()
  } finally {
    await opened.close()
  }
}

const focused = (page: Page) => page.evaluate(() => document.activeElement?.id ?? '')

it('复制、坏图隐藏、复选框半选态与快捷键只靠 data 属性即可生效', async () => {
  const body = `
    <button id="copy" type="button" data-livecell-copy="token-123">copy</button>
    <img id="early" alt="" src="data:image/png;base64,AAAA" data-livecell-hide-broken>
    <img id="late" alt="" src="/missing.png" data-livecell-hide-broken>
    <img id="plain" alt="" src="/missing-plain.png">
    <input id="mixed" type="checkbox" data-livecell-indeterminate><input id="clear" type="checkbox">
    <button id="save" type="button" data-livecell-shortcut='["mod+s"]' x-data="{n:0}" x-on:click="n = n + 1" x-text="n"></button>`
  const init = () => Object.defineProperty(navigator, 'clipboard', { value: { writeText: (text: string) => (((window as ProbeWindow).__copied = text), Promise.resolve()) } })
  const failures = await within(
    body,
    async (page) => {
      await page.click('#copy')
      expect(await page.evaluate(() => (window as ProbeWindow).__copied)).toBe('token-123')
      await page.waitForFunction(() => getComputedStyle(window.element('#late')).display === 'none')
      expect(await page.evaluate(() => getComputedStyle(window.element('#early')).display)).toBe('none')
      expect(await page.evaluate(() => getComputedStyle(window.element('#plain')).display)).not.toBe('none')
      expect(await page.evaluate(() => [window.element<HTMLInputElement>('#mixed').indeterminate, window.element<HTMLInputElement>('#clear').indeterminate])).toStrictEqual([true, false])
      await page.keyboard.press('Control+s')
      await page.keyboard.press('Meta+s')
      await page.keyboard.press('s')
      expect(await page.textContent('#save')).toBe('2')
    },
    { init },
  )
  expect(failures.filter((failure) => !failure.includes('404'))).toStrictEqual([])
})

it('没有提示浮层的纯图标复制按钮复制后换 title 并保留图标，随后复原', async () => {
  const body = '<button id="copy" type="button" title="Copy" data-livecell-copy="$.a" data-kxed-copy-done="Copied"><svg aria-hidden="true"></svg></button>'
  await within(
    body,
    async (page) => {
      await page.click('#copy')
      await page.waitForFunction(() => document.getElementById('copy')?.getAttribute('data-kxed-copied') === 'true')
      expect(await page.getAttribute('#copy', 'title')).toBe('Copied')
      expect(await page.evaluate(() => document.querySelectorAll('#copy svg').length)).toBe(1)
      await page.waitForFunction(() => !document.getElementById('copy')?.hasAttribute('data-kxed-copied'), undefined, { timeout: 5000 })
      expect(await page.getAttribute('#copy', 'title')).toBe('Copy')
    },
    { init: () => Object.defineProperty(navigator, 'clipboard', { value: { writeText: () => Promise.resolve() } }) },
  )
})

it('点击复制按钮后用通知、短暂的已复制状态与 polite 实时播报回应，剪贴板拒绝时提示失败', async () => {
  const body = '<button id="copy" type="button" data-livecell-copy="token-123" data-kxed-copy-done="Copied!">copy</button>'
  const granted = () => Object.defineProperty(navigator, 'clipboard', { value: { writeText: () => Promise.resolve() } })
  const denied = () => Object.defineProperty(navigator, 'clipboard', { value: { writeText: () => Promise.reject(new Error('denied')) } })
  const toast = (page: Page) => page.evaluate(() => [...document.querySelectorAll<HTMLElement>('.kxed-notification')].map((item) => [item.dataset.level, item.textContent.trim()]))
  await within(
    body,
    async (page) => {
      await page.click('#copy')
      await page.waitForFunction(() => document.querySelector('.kxed-notification[data-level="success"]'))
      expect(await toast(page)).toStrictEqual([['success', 'Copied']])
      expect(await page.evaluate(() => document.getElementById('copy')?.getAttribute('data-kxed-copied'))).toBe('true')
      expect(await page.textContent('#copy')).toBe('Copied!')
      expect(await page.evaluate(() => document.querySelector('[data-kxed-copy-live][role="status"][aria-live="polite"]')?.textContent)).toBe('Copied')
      await page.waitForFunction(() => !document.getElementById('copy')?.hasAttribute('data-kxed-copied'), undefined, { timeout: 5000 })
      expect(await page.textContent('#copy')).toBe('copy')
      await page.waitForFunction(() => !document.querySelector('.kxed-notification'), undefined, { timeout: 8000 })
    },
    { init: granted },
  )
  await within(
    body,
    async (page) => {
      await page.click('#copy')
      await page.waitForFunction(() => document.querySelector('.kxed-notification[data-level="danger"]'))
      expect((await toast(page))[0][1]).toMatch(/Could not copy/)
      expect(await page.evaluate(() => document.getElementById('copy')?.getAttribute('data-kxed-copied'))).toBe('false')
      expect(await page.evaluate(() => document.querySelector('[data-kxed-copy-live]')?.textContent ?? '')).toMatch(/Could not copy/)
    },
    { init: denied },
  )
}, 20_000)

it('图标复制按钮复制后把提示文字换成完成文案，随后复原', async () => {
  const body = `<button id="copy" type="button" aria-label="Copy" aria-describedby="tip" data-livecell-copy="token-123" data-kxed-copy-done="Copied">i</button>
    <span id="tip" role="tooltip" hidden>Copy</span>`
  const granted = () => Object.defineProperty(navigator, 'clipboard', { value: { writeText: () => Promise.resolve() } })
  await within(
    body,
    async (page) => {
      await page.click('#copy')
      await page.waitForFunction(() => document.getElementById('copy')?.getAttribute('data-kxed-copied') === 'true')
      expect(await page.textContent('#tip')).toBe('Copied')
      expect(await page.textContent('#copy')).toBe('i')
      await page.waitForFunction(() => !document.getElementById('copy')?.hasAttribute('data-kxed-copied'), undefined, { timeout: 5000 })
      expect(await page.textContent('#tip')).toBe('Copy')
    },
    { init: granted },
  )
}, 20_000)

it('纯图标复制按钮复制后保留图标，用通知显示完成文案', async () => {
  const body = '<button id="copy" type="button" aria-label="Copy" data-livecell-copy="token-123" data-kxed-copy-done="Copied!"><svg></svg></button>'
  const granted = () => Object.defineProperty(navigator, 'clipboard', { value: { writeText: () => Promise.resolve() } })
  await within(
    body,
    async (page) => {
      await page.click('#copy')
      await page.waitForFunction(() => document.querySelector('.kxed-notification')?.textContent?.includes('Copied!'))
      expect(await page.locator('#copy > svg').count()).toBe(1)
      expect(await page.getAttribute('#copy', 'aria-label')).toBe('Copy')
      expect(await page.getAttribute('#copy', 'title')).toBe(null)
    },
    { init: granted },
  )
}, 20_000)

it('非安全上下文没有 navigator.clipboard 时，复制回退到 execCommand', async () => {
  const body = '<button id="copy" type="button" data-livecell-copy="lan-http-token" data-kxed-copy-done="Copied!">copy</button>'
  const init = () => {
    Object.defineProperty(window, 'isSecureContext', { value: false, configurable: true })
    Object.defineProperty(navigator, 'clipboard', { value: undefined, configurable: true })
    document.execCommand = (command) => {
      // 回退路径聚焦的是临时 textarea。
      const input = document.activeElement as HTMLTextAreaElement
      const probe = window as ProbeWindow
      probe.__execCopied = command === 'copy' ? input.value.slice(input.selectionStart, input.selectionEnd) : null
      if (probe.__copyResult === 'throw') throw new Error('simulated')
      return probe.__copyResult === 'success'
    }
  }
  await within(
    body,
    async (page) => {
      for (const value of ['lan-http-token', '文字 😃', 'first\nsecond', '0']) {
        for (const result of ['success', 'failure', 'throw']) {
          await page.evaluate(
            ({ value, result }) => {
              document.querySelectorAll('.kxed-notification').forEach((node) => node.remove())
              ;(window as ProbeWindow).__execCopied = null
              ;(window as ProbeWindow).__copyResult = result
              window.element('#copy').setAttribute('data-livecell-copy', value)
            },
            { value, result },
          )
          await page.click('#copy')
          await page.waitForFunction(() => document.querySelector('.kxed-notification[data-level]'))
          const actual = await page.evaluate(() => ({
            level: window.element('.kxed-notification').dataset.level,
            copied: (window as ProbeWindow).__execCopied,
            feedback: window.element('#copy').getAttribute('data-kxed-copied'),
            remaining: document.querySelectorAll('textarea').length,
          }))
          const success = result === 'success'
          expect(actual, JSON.stringify({ value, result })).toStrictEqual({ level: success ? 'success' : 'danger', copied: value, feedback: String(success), remaining: 0 })
          expect(await focused(page)).toBe('copy')
        }
      }
    },
    { init },
  )
}, 20_000)

it('tabs 指令用方向键、Home、End 移动焦点，按 Delete 点击关闭控件', async () => {
  const body = `
    <div role="tablist" data-livecell-tabs>
      <button id="a" role="tab" type="button">a</button>
      <button id="b" role="tab" type="button" aria-keyshortcuts="Delete">b</button><button id="close-b" type="button" tabindex="-1" x-data="{closed:false}" x-on:click="closed = true" x-text="closed ? 'closed' : 'x'"></button>
      <button id="c" role="tab" type="button" disabled>c</button>
      <button id="d" role="tab" type="button">d</button>
    </div>
    <div role="tablist" aria-orientation="vertical" data-livecell-tabs><button id="v1" role="tab" type="button">1</button><button id="v2" role="tab" type="button">2</button></div>`
  const failures = await within(body, async (page) => {
    await page.focus('#a')
    await page.keyboard.press('ArrowRight')
    expect(await focused(page)).toBe('b')
    await page.keyboard.press('ArrowRight')
    expect(await focused(page)).toBe('d')
    await page.keyboard.press('ArrowRight')
    expect(await focused(page)).toBe('a')
    await page.keyboard.press('End')
    expect(await focused(page)).toBe('d')
    await page.keyboard.press('Home')
    expect(await focused(page)).toBe('a')
    await page.keyboard.press('ArrowLeft')
    expect(await focused(page)).toBe('d')
    await page.focus('#b')
    await page.keyboard.press('Delete')
    expect(await page.textContent('#close-b')).toBe('closed')
    await page.focus('#v1')
    await page.keyboard.press('ArrowRight')
    expect(await focused(page)).toBe('v1')
    await page.keyboard.press('ArrowDown')
    expect(await focused(page)).toBe('v2')
  })
  expect(failures).toStrictEqual([])
})

it('不带修饰键的快捷键在可编辑控件内忽略，弹窗打开时只作用于最上层弹窗', async () => {
  const body = `
    <input id="field" type="text" />
    <button id="bg-btn" type="button" data-livecell-shortcut='["s"]'>bg</button>
    <div id="modal" role="dialog" aria-modal="true" hidden>
      <button id="modal-btn" type="button" data-livecell-shortcut='["s"]'>modal</button>
    </div>`
  const failures = await within(body, async (page) => {
    await page.evaluate(() => {
      ;(window as ProbeWindow).__clicks = { bg: 0, modal: 0 }
      document.getElementById('bg-btn')?.addEventListener('click', () => ((window as ProbeWindow).__clicks.bg += 1))
      document.getElementById('modal-btn')?.addEventListener('click', () => ((window as ProbeWindow).__clicks.modal += 1))
    })
    await page.focus('#field')
    await page.keyboard.press('s')
    expect(await page.evaluate(() => (window as ProbeWindow).__clicks)).toStrictEqual({ bg: 0, modal: 0 })
    await page.evaluate(() => (document.activeElement instanceof HTMLElement ? document.activeElement.blur() : undefined))
    await page.keyboard.press('s')
    expect(await page.evaluate(() => (window as ProbeWindow).__clicks)).toStrictEqual({ bg: 1, modal: 0 })
    await page.evaluate(() => document.getElementById('modal')?.removeAttribute('hidden'))
    await page.keyboard.press('s')
    expect(await page.evaluate(() => (window as ProbeWindow).__clicks)).toStrictEqual({ bg: 1, modal: 1 })
  })
  expect(failures).toStrictEqual([])
})

it('按了未声明的修饰键时快捷键不触发，/ 与 ? 这类符号键只在输入框外生效', async () => {
  const body = `
    <input id="search" type="text" />
    <button id="create" type="button" data-livecell-shortcut='["c"]'>create</button>
    <button id="cmdk" type="button" data-livecell-shortcut='["mod+k"]'>cmdk</button>
    <button id="slash" type="button" data-livecell-shortcut='["/"]'>slash</button>
    <button id="help" type="button" data-livecell-shortcut='["?"]'>help</button>`
  const failures = await within(body, async (page) => {
    await page.evaluate(() => {
      ;(window as ProbeWindow).__hits = { create: 0, cmdk: 0, slash: 0, help: 0 }
      for (const id of Object.keys((window as ProbeWindow).__hits)) {
        document.getElementById(id)?.addEventListener('click', () => ((window as ProbeWindow).__hits[id] += 1))
      }
    })
    // Cmd/Ctrl+C must NOT trigger plain "c"
    await page.keyboard.press('Meta+c')
    await page.keyboard.press('Control+c')
    await page.keyboard.press('Shift+C')
    expect(await page.evaluate(() => (window as ProbeWindow).__hits.create)).toBe(0)
    await page.keyboard.press('c')
    expect(await page.evaluate(() => (window as ProbeWindow).__hits.create)).toBe(1)

    // Cmd+Shift+K must NOT trigger "mod+k"
    await page.keyboard.press('Meta+Shift+K')
    await page.keyboard.press('Control+Shift+K')
    expect(await page.evaluate(() => (window as ProbeWindow).__hits.cmdk)).toBe(0)
    await page.keyboard.press('Control+k')
    expect(await page.evaluate(() => (window as ProbeWindow).__hits.cmdk)).toBe(1)

    // Safe symbol keys "/" and "?" trigger when outside editable inputs
    await page.keyboard.press('/')
    await page.keyboard.press('?')
    expect(await page.evaluate(() => [(window as ProbeWindow).__hits.slash, (window as ProbeWindow).__hits.help])).toStrictEqual([1, 1])

    // Inside editable inputs, "/" and "?" are not hijacked
    await page.focus('#search')
    await page.keyboard.press('/')
    await page.keyboard.press('?')
    expect(await page.evaluate(() => [(window as ProbeWindow).__hits.slash, (window as ProbeWindow).__hits.help])).toStrictEqual([1, 1])
  })
  expect(failures).toStrictEqual([])
})

it('原生账户表单首次提交后置 aria-busy 并拦截重复提交，bfcache 的 pageshow 之后复位', async () => {
  const body = `
    <form id="acct" class="kxed-account-form" action="#submitted">
      <input name="email" value="ada@example.test" />
      <button id="acct-btn" type="submit" class="kxed-button">Sign in</button>
    </form>
    <form id="guarded" data-kxed-submit-guard action="#guarded">
      <button id="guarded-btn" type="submit" class="kxed-button">Save</button>
    </form>`
  const failures = await within(body, async (page) => {
    const result = await page.evaluate(() => {
      const acct = window.element('#acct')
      const acctBtn = window.element('#acct-btn')
      const guarded = window.element('#guarded')
      const guardedBtn = window.element('#guarded-btn')

      let acctAllowed = 0
      let guardedAllowed = 0
      const fireSubmit = (form: HTMLElement, submitter: HTMLElement) => {
        const ev = new SubmitEvent('submit', { bubbles: true, cancelable: true, submitter })
        form.dispatchEvent(ev)
        return !ev.defaultPrevented
      }

      if (fireSubmit(acct, acctBtn)) acctAllowed += 1
      const busyAfterFirst = acctBtn.getAttribute('aria-busy')
      if (fireSubmit(acct, acctBtn)) acctAllowed += 1

      if (fireSubmit(guarded, guardedBtn)) guardedAllowed += 1
      if (fireSubmit(guarded, guardedBtn)) guardedAllowed += 1

      const pageshow = new Event('pageshow')
      Object.defineProperty(pageshow, 'persisted', { value: true })
      window.dispatchEvent(pageshow)
      const busyAfterPageshow = acctBtn.getAttribute('aria-busy')
      if (fireSubmit(acct, acctBtn)) acctAllowed += 1

      return { acctAllowed, guardedAllowed, busyAfterFirst, busyAfterPageshow, guardedBusy: guardedBtn.getAttribute('aria-busy') }
    })
    expect(result.acctAllowed).toBe(2)
    expect(result.guardedAllowed).toBe(1)
    expect(result.busyAfterFirst).toBe('true')
    expect(result.busyAfterPageshow).toBe(null)
    expect(result.guardedBusy).toBe(null)
  })
  expect(failures).toStrictEqual([])
})

it('点击 PAT 能力分组开关时只全选或取消本组复选框，并同步按钮文字', async () => {
  const body = `
    <div class="kxed-fly-pat-ability-group" id="g1">
      <button id="toggle-g1" type="button" data-kxed-pat-group-toggle="true" data-label-select-all="全选" data-label-deselect-all="取消全选">全选</button>
      <input id="a1" type="checkbox" name="abilities" value="hub:read" />
      <input id="a2" type="checkbox" name="abilities" value="hub:write" />
    </div>
    <div class="kxed-fly-pat-ability-group" id="g2">
      <button id="toggle-g2" type="button" data-kxed-pat-group-toggle="true" data-label-select-all="全选" data-label-deselect-all="取消全选">全选</button>
      <input id="b1" type="checkbox" name="abilities" value="attr:read" />
    </div>`
  const failures = await within(body, async (page) => {
    await page.click('#toggle-g1')
    const afterSelect = await page.evaluate(() => ({
      a1: window.element<HTMLInputElement>('#a1').checked,
      a2: window.element<HTMLInputElement>('#a2').checked,
      b1: window.element<HTMLInputElement>('#b1').checked,
      label1: window.element('#toggle-g1').textContent,
      label2: window.element('#toggle-g2').textContent,
    }))
    expect(afterSelect).toStrictEqual({ a1: true, a2: true, b1: false, label1: '取消全选', label2: '全选' })

    await page.click('#a1')
    expect(await page.evaluate(() => window.element('#toggle-g1').textContent)).toBe('全选')

    await page.click('#toggle-g1')
    expect(await page.evaluate(() => window.element('#toggle-g1').textContent)).toBe('取消全选')

    await page.click('#toggle-g1')
    const afterClear = await page.evaluate(() => ({
      a1: window.element<HTMLInputElement>('#a1').checked,
      a2: window.element<HTMLInputElement>('#a2').checked,
      label1: window.element('#toggle-g1').textContent,
    }))
    expect(afterClear).toStrictEqual({ a1: false, a2: false, label1: '全选' })
  })
  expect(failures).toStrictEqual([])
})

it('点击 dismiss-target 按钮移除最近的匹配容器，禁用的按钮不移除', async () => {
  const body = `
    <section id="reveal-1" class="kxed-fly-pat-reveal">
      <code>pat_secret_123</code>
      <button id="dismiss-1" type="button" data-kxed-dismiss-target=".kxed-fly-pat-reveal">我已保存</button>
    </section>
    <section id="reveal-2" class="kxed-fly-pat-reveal">
      <button id="dismiss-disabled" type="button" disabled data-kxed-dismiss-target=".kxed-fly-pat-reveal">禁用</button>
    </section>`
  const failures = await within(body, async (page) => {
    await page.click('#dismiss-1')
    expect(await page.evaluate(() => document.getElementById('reveal-1'))).toBe(null)
    expect(await page.evaluate(() => document.getElementById('reveal-2'))).not.toBe(null)
    await page.evaluate(() => document.getElementById('dismiss-disabled')?.click())
    expect(await page.evaluate(() => document.getElementById('reveal-2'))).not.toBe(null)
  })
  expect(failures).toStrictEqual([])
})

it('聚焦被 sticky 末列挡住的控件时滚动露出，聚焦固定列内的控件时不滚动', async () => {
  const body = `
    <div id="pin-scroll" class="kxed-table-scroll" style="width:300px;overflow-x:auto">
      <table style="width:800px;border-collapse:separate;border-spacing:0"><tbody><tr>
        <td style="width:300px">a</td>
        <td style="width:300px">b</td>
        <td id="covered" style="width:100px"><button id="under" type="button">x</button></td>
        <td data-pin="end" style="position:sticky;inset-inline-end:0;width:100px;background:#fff"><button id="pinned" type="button">p</button></td>
      </tr></tbody></table>
    </div>`
  const failures = await within(body, async (page) => {
    const state = await page.evaluate(() => {
      const scroll = window.element('#pin-scroll')
      const overlap = () => {
        const a = window.element('#under').getBoundingClientRect()
        const b = window.element('[data-pin]').getBoundingClientRect()
        return a.right > b.left && a.left < b.right
      }
      scroll.scrollLeft = 0
      window.element('#under').focus()
      const afterUnder = { overlap: overlap(), scrolled: scroll.scrollLeft }
      scroll.scrollLeft = 0
      window.element('#pinned').focus()
      return { afterUnder, afterPinned: scroll.scrollLeft }
    })
    expect(state.afterUnder.overlap).toBe(false)
    expect(state.afterUnder.scrolled > 0).toBeTruthy()
    expect(state.afterPinned).toBe(0)
  })
  expect(failures).toStrictEqual([])
})

it('快捷键解析结果按元素缓存，按键不匹配时不查可见性与弹窗', async () => {
  const body = `
    <button id="save" type="button" data-livecell-shortcut='["mod+s"]'>save</button>
    <div id="modal" role="dialog" aria-modal="true" hidden></div>`
  const failures = await within(body, async (page) => {
    const counts = await page.evaluate(() => {
      let parseCalls = 0
      let styleCalls = 0
      const origParse = JSON.parse
      const origStyle = window.getComputedStyle
      JSON.parse = (...args) => {
        parseCalls += 1
        return origParse(...args)
      }
      window.getComputedStyle = (...args) => {
        styleCalls += 1
        return origStyle(...args)
      }
      for (let i = 0; i < 5; i += 1) {
        window.dispatchEvent(new KeyboardEvent('keydown', { key: 'a', bubbles: true, cancelable: true }))
      }
      const afterMisses = { parseCalls, styleCalls }
      window.element('#save').dataset.livecellShortcut = '["a"]'
      let clicked = 0
      window.element('#save').addEventListener('click', () => (clicked += 1))
      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'a', bubbles: true, cancelable: true }))
      JSON.parse = origParse
      window.getComputedStyle = origStyle
      return { afterMisses, parseCalls, clicked }
    })
    expect(counts.afterMisses.parseCalls, '绑定应只解析一次并缓存在 WeakMap 里').toBe(1)
    expect(counts.afterMisses.styleCalls, '不匹配的 keydown 不得触发 getComputedStyle').toBe(0)
    expect(counts.parseCalls, '改动 data-livecell-shortcut 应让缓存失效').toBe(2)
    expect(counts.clicked).toBe(1)
  })
  expect(failures).toStrictEqual([])
})
