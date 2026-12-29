import type { Browser, Frame, Page } from 'playwright-core'
import { readFileSync } from 'node:fs'
import { defined } from '#tests/defined'
import { installPageHelpers } from '#tests/page-helpers'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { ASSETS } from '#tests/paths'
import { bundle, launchBrowser } from '#tests/real-browser'

const ORIGIN = 'http://kxed.test'
const LIGHT = 'rgb(0, 0, 1)'
const DARK = 'rgb(0, 0, 2)'
const PROBE = `<style>body { background-color: light-dark(${LIGHT}, ${DARK}) }</style>`
const RUNTIME = '<script defer src="/runtime.js"></script><script defer src="/alpine.js"></script>'

type ProbeWindow = Window & typeof globalThis & { firstPaint: string; followed: string }

const asset = (name: string) => readFileSync(ASSETS + name, 'utf8')
const color = (target: Page | Frame) => target.evaluate(() => getComputedStyle(document.body).backgroundColor)
const mode = (target: Page | Frame) => target.evaluate(() => document.documentElement.getAttribute('data-kxed-theme'))

let browser: Browser
let served: Record<string, [string, string]>
beforeAll(async () => {
  browser = await launchBrowser()
  served = {
    '/theme.js': ['text/javascript', await bundle('src/entries/theme.ts')],
    '/runtime.js': ['text/javascript', await bundle('tests/support/runtime-entry.ts')],
    '/alpine.js': ['text/javascript', asset('vendor/alpine-csp.min.js')],
    '/__theme.js': ['text/javascript', asset('frontend-theme.js')],
    '/style.css': ['text/css', ['tokens.css', 'color.css', 'motion.css'].map(asset).join('\n')],
  }
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

// 正文末尾的内联脚本记下首屏配色：此时 theme.js 已执行，延后加载的 runtime 还没有。
function markup({ html = '', script = '', head = RUNTIME, body = '' }) {
  return `<!doctype html><html ${html}><head><script ${script} src="/theme.js"></script><link rel="stylesheet" href="/style.css">${PROBE}${head}</head>
    <body>${body}<script>window.firstPaint = getComputedStyle(document.body).backgroundColor</script></body></html>`
}

// saved 为 'denied' 时读写 localStorage 都抛错，与禁用了站点数据的浏览器一致。
async function visit(pages: Record<string, string>, { system = 'light', saved }: { system?: 'light' | 'dark'; saved?: string | null }, run: (page: Page) => Promise<void>) {
  const context = await browser.newContext({ colorScheme: system })
  await installPageHelpers(context)
  const page = await context.newPage()
  const failures: string[] = []
  page.on('pageerror', (error) => failures.push(error.message))
  await page.addInitScript((value) => {
    if (value === 'denied') {
      Object.defineProperty(window, 'localStorage', {
        get() {
          throw new DOMException('denied', 'SecurityError')
        },
      })
    } else if (value) localStorage.setItem('kxed-theme', value)
  }, saved)
  await page.route(ORIGIN + '/**', (route) => {
    const path = new URL(route.request().url()).pathname
    const [contentType, body] = served[path] ?? (['text/html', pages[path]] as const)
    return route.fulfill({ contentType, body })
  })
  try {
    await page.goto(ORIGIN + '/')
    await run(page)
    expect(failures).toStrictEqual([])
  } finally {
    await context.close()
  }
}

async function expectShows(page: Page, expected: ReturnType<typeof resolve>, label = '主题属性、首屏配色与当前配色') {
  const seen = { mode: await mode(page), first: await page.evaluate(() => (window as ProbeWindow).firstPaint), now: await color(page) }
  expect(seen, label).toStrictEqual({ mode: expected.mode, first: expected.color, now: expected.color })
}

const resolve = (chosen: string, system?: string) => ({ mode: chosen, color: (chosen === 'system' ? system : chosen) === 'dark' ? DARK : LIGHT })
const declare = (value: string) => (value ? `data-kxed-default-theme="${value}"` : '')

it('任意保存值、默认档与系统配色下，页面从首屏到 runtime 启动保持同一种颜色', async () => {
  // 保存的选择 -> 三种默认配色下应得的档位。
  const table = [
    { saved: null, none: 'system', light: 'light', dark: 'dark' },
    { saved: 'light', none: 'light', light: 'light', dark: 'light' },
    { saved: 'dark', none: 'dark', light: 'dark', dark: 'dark' },
    { saved: 'system', none: 'system', light: 'system', dark: 'system' },
    { saved: 'denied', none: 'system', light: 'light', dark: 'dark' },
  ]
  for (const { saved, ...row } of table) {
    for (const [fallback, chosen] of Object.entries(row)) {
      const html = fallback === 'none' ? '' : `data-kxed-theme="${fallback}" ${declare(fallback)}`
      for (const system of ['light', 'dark'] as const) {
        await visit({ '/': markup({ html }) }, { system, saved }, async (page) => {
          expect(await page.evaluate(() => window.$kxed.theme.mode)).toBe(chosen)
          await expectShows(page, resolve(chosen, system), `保存 ${saved}，默认 ${fallback}，系统 ${system}`)
        })
      }
    }
  }
}, 60_000)

it('没有 runtime 的登录页按脚本标签的默认值、保存的选择与系统实时变化取色', async () => {
  const signIn = (fallback: string) => ({ '/': markup({ script: declare(fallback), head: '' }) })
  await visit(signIn('dark'), {}, (page) => expectShows(page, resolve('dark')))
  await visit(signIn('dark'), { saved: 'light' }, (page) => expectShows(page, resolve('light')))
  await visit(signIn(''), { system: 'dark' }, async (page) => {
    await expectShows(page, resolve('system', 'dark'))
    await page.emulateMedia({ colorScheme: 'light' })
    expect(await color(page)).toBe(LIGHT)
  })
})

it('脚本标签上的默认值同样传到 runtime', async () => {
  await visit({ '/': markup({ script: declare('dark') }) }, {}, (page) => expectShows(page, resolve('dark')))
})

it('嵌入的 frontend 页面跟随外层页面的默认档与之后的切换', async () => {
  const pages = {
    '/': markup({ html: `data-kxed-theme="dark" ${declare('dark')}`, body: '<iframe src="/frontend"></iframe>' }),
    '/frontend': `<!doctype html><html><head><script src="/__theme.js"></script><link rel="stylesheet" href="/style.css">${PROBE}</head><body></body></html>`,
  }
  await visit(pages, {}, async (page) => {
    const frame = defined(page.frames()[1], '内嵌页面')
    expect(await mode(frame)).toBe('dark')
    expect(await color(frame)).toBe(DARK)
    await page.evaluate(() => window.$kxed.theme.set('light'))
    await frame.waitForFunction((expected) => getComputedStyle(document.body).backgroundColor === expected, LIGHT)
  })
})

it('切换主题时立即重绘，悬停过渡照常生效', async () => {
  const head = `<style>
    #box { color: light-dark(${LIGHT}, ${DARK}); transition: color 10s !important; }
    #box::before { content: 'x'; color: light-dark(${LIGHT}, ${DARK}); transition: color 10s; }
    #box.on { color: rgb(200, 0, 0); }
  </style>${RUNTIME}`
  await visit({ '/': markup({ head, body: '<p id="box"></p>' }) }, {}, async (page) => {
    const read = () => page.evaluate(() => ({ box: getComputedStyle(window.element('#box')).color, before: getComputedStyle(window.element('#box'), '::before').color, running: document.getAnimations().length }))
    for (const [next, expected] of [
      ['dark', DARK],
      ['light', LIGHT],
    ] as const) {
      await page.evaluate((value) => window.$kxed.theme.set(value), next)
      expect(await read()).toStrictEqual({ box: expected, before: expected, running: 0 })
    }
    await page.evaluate(() => {
      window.$kxed.theme.set('system')
      window.addEventListener('kxed:theme.changed', (event) => ((window as ProbeWindow).followed = (event as CustomEvent<{ resolved: string }>).detail.resolved))
    })
    await page.emulateMedia({ colorScheme: 'dark' })
    await page.waitForFunction(() => (window as ProbeWindow).followed === 'dark')
    expect(await read()).toStrictEqual({ box: DARK, before: DARK, running: 0 })
    await page.evaluate(() => window.element('#box').classList.add('on'))
    expect((await read()).running).toBe(1)
  })
})
