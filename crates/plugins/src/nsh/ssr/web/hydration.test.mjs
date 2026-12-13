import assert from 'node:assert/strict'
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { after, test } from 'node:test'
import { pathToFileURL } from 'node:url'
import { cli } from '../build/bundle.mjs'
import { patchPlayer } from './patch.mjs'

const dependencies = createRequire(new URL('../build/package.json', import.meta.url))
const { GlobalRegistrator } = await import(pathToFileURL(dependencies.resolve('@happy-dom/global-registrator')))
const { web } = cli()
const tmp = mkdtempSync(join(tmpdir(), 'kx-nsh-hydrate-'))
after(() => rmSync(tmp, { recursive: true, force: true }))
const entry = join(tmp, 'nsh.js')
const wasm = readFileSync(join(web, 'nsh-browser.wasm'))
writeFileSync(join(tmp, 'package.json'), '{"type":"module"}')
cpSync(join(web, 'browser'), join(tmp, 'browser'), { recursive: true })
writeFileSync(entry, patchPlayer(readFileSync(join(web, 'nsh.js'), 'utf8')))

async function mount(t, body) {
  GlobalRegistrator.register({ url: 'https://example.test/' })
  globalThis.visualViewport = null
  let player
  t.after(async () => {
    player?.stop()
    delete globalThis.visualViewport
    await GlobalRegistrator.unregister()
  })
  const { createPlayer } = await import(pathToFileURL(entry))
  const container = document.createElement('main')
  container.innerHTML = `<div class="nsh-root" data-nsh-ssr>${body}</div>`
  document.body.append(container)
  const root = container.firstElementChild
  const signals = []
  container.addEventListener('nsh:hydrated', e => signals.push(e.target))
  player = await createPlayer(container, { wasm: new Response(wasm), history: false })
  player.reset()
  assert.equal(container.childElementCount, 1)
  assert.ok(container.firstElementChild === root)
  return { player, root, signals }
}

test('首帧可以挂多个根视图，客户端只重建失配的子树并按最终顺序放回保留的节点', async t => {
  const { player, root, signals } = await mount(t, `
    <div data-nsh-kind="scroll">
      <div data-nsh-kind="view" data-testid="chart"></div>
      <h2 data-nsh-kind="text"><span class="nsh-run">旧标题</span></h2>
      <h1 data-nsh-kind="text" data-testid="title" style="display:flex">
        <span class="nsh-run" style="font-size:40px">服务端</span>
      </h1>
      <div data-nsh-kind="view" data-testid="removed"></div>
    </div>
    <div data-nsh-kind="image"><img class="nsh-fill"></div>`)
  const [scroll, banner] = root.children
  const [chart, old, heading, removed] = scroll.children
  const run = heading.querySelector('span')
  const img = banner.firstElementChild
  scroll.scrollTop = 42
  player.apply([])
  assert.equal(signals.length, 0)
  assert.equal(root.hasAttribute('data-nsh-ssr'), true)
  player.apply([
    ['c', 2, 'scroll'], ['i', 1, 2],
    ['c', 3, 'canvas'], ['i', 2, 3], ['vp', 3, { testID: 'chart' }],
    ['c', 4, 'text'], ['i', 2, 4], ['vp', 4, { role: 'header', level: 3 }],
    ['c', 5, 'text'], ['i', 2, 5, 3], ['vp', 5, { role: 'header', level: 1, testID: 'title' }],
    ['t', 5, 0, 0, 0, 0, [[0, 0, '本地', 0, 0]], []],
    ['c', 6, 'image'], ['i', 1, 6],
  ])
  assert.equal(signals.length, 0)
  player.startedApp()
  await Promise.resolve()
  assert.equal(signals.length, 1)
  assert.ok(signals[0] === root)
  assert.equal(root.dataset.nshHydrated, 'true')
  assert.equal(root.hasAttribute('data-nsh-ssr'), false)
  assert.equal(scroll.scrollTop, 42)
  const views = scroll.querySelectorAll(':scope > .nsh-v')
  assert.ok(views[0] === heading)
  assert.ok(heading.firstElementChild === run)
  assert.equal(run.textContent, '本地')
  assert.equal(run.style.fontSize, '')
  assert.equal(heading.style.display, '')
  assert.ok(root.querySelector('img') === img)
  assert.equal(views[1].firstElementChild.localName, 'canvas')
  assert.equal(views[2].localName, 'h3')
  for (const stale of [chart, old, removed]) assert.equal(stale.isConnected, false)
  player.apply([['t', 5, 0, 0, 0, 0, [[0, 0, '更新', 0, 0]], []]])
  await Promise.resolve()
  assert.equal(run.textContent, '更新')
  assert.equal(signals.length, 1)
})

test('接管前的编辑、焦点、选区不会被过期的引擎指令覆盖，确认后允许更新', async t => {
  const { player, root } = await mount(t, `
    <div data-nsh-kind="input" data-testid="a"><input class="nsh-field" value="初始"></div>
    <div data-nsh-kind="input" data-testid="b"><textarea class="nsh-field">初始</textarea></div>`)
  const field = root.querySelector('input')
  const note = root.querySelector('textarea')
  field.value = '本地编辑'
  note.value = '尚未提交'
  field.focus()
  field.setSelectionRange(1, 3)
  player.startedApp()
  player.apply([
    ['c', 2, 'input'], ['vp', 2, { testID: 'b' }],
    ['in', 2, { multiline: true, editable: true, autoFocus: true }], ['iv', 2, '初始', 0], ['i', 1, 2],
    ['c', 3, 'input'], ['vp', 3, { testID: 'a' }],
    ['in', 3, { editable: true }], ['iv', 3, '初始', 0], ['i', 1, 3],
  ])
  assert.ok(root.querySelector('input') === field)
  assert.ok(root.querySelector('.nsh-v').firstElementChild === note)
  assert.ok(document.activeElement === field)
  assert.deepEqual([field.selectionStart, field.selectionEnd], [1, 3])
  player.apply([['iv', 3, '过期', 0], ['iv', 2, '过期', 0]])
  assert.equal(field.value, '本地编辑')
  assert.equal(note.value, '尚未提交')
  field.value = '继续编辑'
  field.dispatchEvent(new InputEvent('input', { bubbles: true }))
  player.apply([['iv', 3, '过期', 1], ['iv', 2, '收到', 1]])
  assert.equal(field.value, '继续编辑')
  assert.equal(note.value, '收到')
  player.apply([['iv', 3, '已保存', 2]])
  assert.equal(field.value, '已保存')
})

test('静态链接保留原生行为，ClientOnly 等第一个真实子节点插入才移除占位', async t => {
  const { player, root } = await mount(t, `
    <div data-nsh-kind="view" data-testid="kx:server:doc" data-nsh-boundary="server">
      <div data-nsh-content><a href="#article">正文</a></div>
    </div>
    <div data-nsh-kind="view" data-testid="kx:client:plot" data-nsh-boundary="client">
      <div data-nsh-content>载入中</div>
    </div>`)
  const article = root.querySelector('a')
  const placeholder = root.querySelector('[data-nsh-boundary=client] > div')
  player.startedApp()
  player.apply([
    ['c', 2, 'view'], ['vp', 2, { testID: 'kx:server:doc' }], ['i', 1, 2],
    ['c', 3, 'view'], ['vp', 3, { testID: 'kx:client:plot' }], ['i', 1, 3],
  ])
  assert.equal(placeholder.isConnected, true)
  player.apply([['c', 4, 'canvas'], ['i', 3, 4]])
  assert.equal(placeholder.isConnected, false)
  assert.equal(root.querySelectorAll('canvas').length, 1)
  assert.ok(root.querySelector('a') === article)
  const event = new MouseEvent('mousedown', { bubbles: true, cancelable: true })
  article.dispatchEvent(event)
  assert.equal(event.defaultPrevented, false)
})

test('空 SSR 根仍可接管，再次启动恢复播放器的清空逻辑', async t => {
  const { player, root, signals } = await mount(t, '')
  player.startedApp()
  player.apply([['c', 2, 'view'], ['i', 1, 2]])
  await Promise.resolve()
  assert.equal(signals.length, 1)
  assert.equal(root.querySelectorAll('.nsh-v').length, 1)
  player.reset()
  assert.equal(root.hasAttribute('data-nsh-hydrated'), false)
  assert.equal(root.querySelectorAll('.nsh-v').length, 0)
})

test('上层语义元素失配时 ServerOnly 原文仍能回到正确位置', async t => {
  const { player, root } = await mount(t, `
    <div data-nsh-kind="view" role="paragraph">
      <div data-nsh-kind="view" data-testid="kx:server:section" data-nsh-boundary="server">
        <div data-nsh-content><strong>正文</strong></div>
      </div>
    </div>`)
  const text = root.querySelector('strong')
  player.startedApp()
  player.apply([
    ['c', 2, 'view'], ['vp', 2, { element: 'article' }], ['i', 1, 2],
    ['c', 3, 'view'], ['vp', 3, { testID: 'kx:server:section' }], ['i', 2, 3],
  ])
  assert.ok(root.querySelector('article [data-nsh-boundary=server] strong') === text)
  player.apply([['r', 3], ['d', 3]])
  assert.equal(text.isConnected, false)
  player.apply([['c', 4, 'view'], ['i', 2, 4], ['vp', 4, { testID: 'kx:server:section' }]])
  assert.ok(root.querySelector('article strong') === text)
})

test('重复挂载容器中的 SSR 根节点时拒绝认领，保留两个原节点', async t => {
  const { root } = await mount(t, '')
  const container = root.parentElement
  const extra = root.cloneNode(false)
  container.append(extra)
  const { createPlayer } = await import(pathToFileURL(entry))
  await assert.rejects(createPlayer(container, { wasm: new Response(wasm) }), /多个 SSR 根节点/)
  assert.ok(container.firstElementChild === root && container.lastElementChild === extra)
})

test('zIndex 改变绘制顺序时，同级无 testID 的编辑仍属于原字段', async t => {
  const { player, root } = await mount(t, `
    <div data-nsh-kind="view" data-nsh-order="0">
      <div data-nsh-kind="input" data-nsh-order="2"><input class="nsh-field" placeholder="昵称"></div>
      <div data-nsh-kind="input" data-nsh-order="1" data-testid="alias"><input class="nsh-field" placeholder="备注"></div>
      <div data-nsh-kind="input" data-nsh-order="0"><input class="nsh-field" placeholder="收货人"></div>
    </div>`)
  const [nickname, alias, recipient] = root.querySelectorAll('input')
  nickname.value = '水合前昵称'
  nickname.focus()
  nickname.setSelectionRange(1, 3)
  player.startedApp()
  player.apply([
    ['c', 2, 'view'], ['i', 1, 2],
    ['c', 3, 'input'], ['in', 3, { editable: true, placeholder: '昵称' }], ['iv', 3, '', 0], ['i', 2, 3],
    ['c', 4, 'input'], ['in', 4, { editable: true, placeholder: '收货人' }], ['iv', 4, '', 0], ['i', 2, 4, 3],
    ['c', 5, 'input'], ['vp', 5, { testID: 'alias' }],
    ['in', 5, { editable: true, placeholder: '备注' }], ['i', 2, 5, 3],
  ])
  assert.equal(nickname.placeholder, '昵称')
  assert.equal(recipient.placeholder, '收货人')
  const inputs = root.querySelectorAll('input')
  assert.ok(inputs[0] === recipient && inputs[1] === alias && inputs[2] === nickname)
  assert.ok(document.activeElement === nickname)
  assert.deepEqual([nickname.selectionStart, nickname.selectionEnd], [1, 3])
  player.apply([['iv', 3, '旧昵称', 0], ['iv', 4, '新收货人', 0]])
  assert.equal(nickname.value, '水合前昵称')
  assert.equal(recipient.value, '新收货人')
  assert.equal(root.querySelectorAll('[data-nsh-order]').length, 0)
})

test('接管前的超长编辑按 nsh 字符规则回放，不截断组合字符或未修改的应用值', async t => {
  const { player, root } = await mount(t, `
    <div data-nsh-kind="input"><input class="nsh-field"></div>
    <div data-nsh-kind="input"><textarea class="nsh-field"></textarea></div>
    <div data-nsh-kind="input"><input class="nsh-field"></div>
    <div data-nsh-kind="input"><input class="nsh-field" value="未修改的初始值"></div>`)
  const [digits, emoji, cluster, unchanged] = root.querySelectorAll('.nsh-field')
  digits.value = '123456'
  emoji.value = '甲🙂乙🙂丙'
  cluster.value = '甲乙丙👍🏾丁'
  digits.focus()
  digits.setSelectionRange(2, 6)
  player.startedApp()
  player.apply([2, 3, 4, 5].flatMap(id => [
    ['c', id, 'input'], ['in', id, { editable: true, multiline: id === 3, maxLength: 4 }],
    ['iv', id, id === 5 ? '未修改的初始值' : '', 0], ['i', 1, id],
  ]))
  player.apply([['iv', 2, '旧值', 0], ['iv', 3, '旧值', 0], ['iv', 4, '旧值', 0]])
  assert.equal(digits.value, '1234')
  assert.equal(emoji.value, '甲🙂乙🙂')
  assert.equal(emoji.maxLength, '甲🙂乙🙂'.length)
  assert.equal(cluster.value, '甲乙丙')
  assert.equal(unchanged.value, '未修改的初始值')
  assert.ok(document.activeElement === digits)
  assert.deepEqual([digits.selectionStart, digits.selectionEnd], [2, 4])
  player.apply([['iv', 2, '确认', 1], ['iv', 3, '确认', 1], ['iv', 4, '确认', 1]])
  assert.deepEqual([digits.value, emoji.value, cluster.value], ['确认', '确认', '确认'])
})

test('导航栈首屏只渲染顶层时，保留绘制序号的空位', async t => {
  const { player, root } = await mount(t, `
    <div data-nsh-kind="stack">
      <div data-nsh-kind="screen" data-nsh-order="1">
        <div data-nsh-kind="input"><input class="nsh-field"></div>
      </div>
    </div>`)
  const field = root.querySelector('input')
  field.value = '顶层'
  field.focus()
  player.startedApp()
  player.apply([
    ['c', 2, 'stack'], ['i', 1, 2],
    ['c', 3, 'screen'], ['i', 2, 3],
    ['c', 4, 'input'], ['in', 4, { editable: true, placeholder: '下层' }], ['i', 3, 4],
    ['c', 5, 'screen'], ['i', 2, 5],
    ['c', 6, 'input'], ['in', 6, { editable: true, placeholder: '顶层' }], ['i', 5, 6],
  ])
  assert.ok(root.querySelectorAll('input')[1] === field)
  assert.equal(field.placeholder, '顶层')
  assert.ok(document.activeElement === field)
})
