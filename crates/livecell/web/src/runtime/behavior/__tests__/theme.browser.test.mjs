import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { ASSETS } from '#tests/paths'
import { bundle, launchBrowser } from '#tests/real-browser'

const ORIGIN = 'http://kxed.test'
const LIGHT = 'rgb(0, 0, 1)'
const DARK = 'rgb(0, 0, 2)'
const PROBE = `<style>body { background-color: light-dark(${LIGHT}, ${DARK}) }</style>`
const RUNTIME = '<script defer src="/runtime.js"></script><script defer src="/alpine.js"></script>'

const asset = (name) => readFileSync(ASSETS + name, 'utf8')
const color = (target) => target.evaluate(() => getComputedStyle(document.body).backgroundColor)
const mode = (target) => target.evaluate(() => document.documentElement.getAttribute('data-kxed-theme'))

let browser
let served
beforeAll(async () => {
  browser = await launchBrowser()
  served = {
    '/theme.js': ['text/javascript', await bundle('src/entries/theme.ts')],
    '/runtime.js': ['text/javascript', await bundle('tests/support/runtime-entry.mjs')],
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
async function visit(pages, { system = 'light', saved = null }, run) {
  const context = await browser.newContext({ colorScheme: system })
  const page = await context.newPage()
  const failures = []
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
    const [contentType, body] = served[path] ?? ['text/html', pages[path]]
    return route.fulfill({ contentType, body })
  })
  try {
    await page.goto(ORIGIN + '/')
    await run(page)
    assert.deepEqual(failures, [])
  } finally {
    await context.close()
  }
}

// node:assert 的 message 显式传 undefined 时，断言失败会变成参数类型错误，看不到差异。
async function shows(page, expected, label = '主题属性、首屏配色与当前配色') {
  const seen = { mode: await mode(page), first: await page.evaluate(() => window.firstPaint), now: await color(page) }
  assert.deepEqual(seen, { mode: expected.mode, first: expected.color, now: expected.color }, label)
}

const resolve = (chosen, system) => ({ mode: chosen, color: (chosen === 'system' ? system : chosen) === 'dark' ? DARK : LIGHT })
const declare = (value) => (value ? `data-kxed-default-theme="${value}"` : '')

test('a page keeps one color from first paint through runtime startup for every saved choice, default and system scheme', async () => {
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
      for (const system of ['light', 'dark']) {
        await visit({ '/': markup({ html }) }, { system, saved }, async (page) => {
          assert.equal(await page.evaluate(() => window.$kxed.theme.mode), chosen)
          await shows(page, resolve(chosen, system), `保存 ${saved}，默认 ${fallback}，系统 ${system}`)
        })
      }
    }
  }
}, 60_000)

test('a sign-in page without the runtime follows the default on the script tag, the saved choice and live system changes', async () => {
  const signIn = (fallback) => ({ '/': markup({ script: declare(fallback), head: '' }) })
  await visit(signIn('dark'), {}, (page) => shows(page, resolve('dark')))
  await visit(signIn('dark'), { saved: 'light' }, (page) => shows(page, resolve('light')))
  await visit(signIn(''), { system: 'dark' }, async (page) => {
    await shows(page, resolve('system', 'dark'))
    await page.emulateMedia({ colorScheme: 'light' })
    assert.equal(await color(page), LIGHT)
  })
})

test('the default on the script tag also reaches the runtime', async () => {
  await visit({ '/': markup({ script: declare('dark') }) }, {}, (page) => shows(page, resolve('dark')))
})

test('an embedded frontend page follows the default of the surrounding page and later switches', async () => {
  const pages = {
    '/': markup({ html: `data-kxed-theme="dark" ${declare('dark')}`, body: '<iframe src="/frontend"></iframe>' }),
    '/frontend': `<!doctype html><html><head><script src="/__theme.js"></script><link rel="stylesheet" href="/style.css">${PROBE}</head><body></body></html>`,
  }
  await visit(pages, {}, async (page) => {
    const frame = page.frames()[1]
    assert.equal(await mode(frame), 'dark')
    assert.equal(await color(frame), DARK)
    await page.evaluate(() => window.$kxed.theme.set('light'))
    await frame.waitForFunction((expected) => getComputedStyle(document.body).backgroundColor === expected, LIGHT)
  })
})

test('switching the theme repaints at once while hover transitions keep working', async () => {
  const head = `<style>
    #box { color: light-dark(${LIGHT}, ${DARK}); transition: color 10s !important; }
    #box::before { content: 'x'; color: light-dark(${LIGHT}, ${DARK}); transition: color 10s; }
    #box.on { color: rgb(200, 0, 0); }
  </style>${RUNTIME}`
  await visit({ '/': markup({ head, body: '<p id="box"></p>' }) }, {}, async (page) => {
    const read = () => page.evaluate(() => ({ box: getComputedStyle(document.querySelector('#box')).color, before: getComputedStyle(document.querySelector('#box'), '::before').color, running: document.getAnimations().length }))
    for (const [next, expected] of [
      ['dark', DARK],
      ['light', LIGHT],
    ]) {
      await page.evaluate((value) => window.$kxed.theme.set(value), next)
      assert.deepEqual(await read(), { box: expected, before: expected, running: 0 })
    }
    await page.evaluate(() => {
      window.$kxed.theme.set('system')
      window.addEventListener('kxed:theme.changed', (event) => (window.followed = event.detail.resolved))
    })
    await page.emulateMedia({ colorScheme: 'dark' })
    await page.waitForFunction(() => window.followed === 'dark')
    assert.deepEqual(await read(), { box: DARK, before: DARK, running: 0 })
    await page.evaluate(() => document.querySelector('#box').classList.add('on'))
    assert.equal((await read()).running, 1)
  })
})
