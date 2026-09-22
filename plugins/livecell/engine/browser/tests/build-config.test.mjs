import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { test } from 'vite-plus/test'
import config from '../../vite.config.ts'

// pack 的 entry 允许写成字符串、数组或映射，护栏断言的是归一化后的入口集合，
// 不是源码写法，因此改写形式不会绕过它。
function entryList(entry) {
  if (typeof entry === 'string') return [entry]
  if (Array.isArray(entry)) return [...entry]
  return Object.values(entry || {})
}

test('bundle config keeps the single unminified-forbidden runtime pack', () => {
  const packs = Array.isArray(config.pack) ? config.pack : [config.pack]
  assert.equal(packs.length, 1)
  const pack = packs[0]
  assert.deepEqual(entryList(pack.entry), ['browser/index.ts'])

  // outDir 与仓库内 vendor IIFE、主题 CSS 共用 assets/：clean 为 true 时一次 bundle
  // 就会删掉它们，而这些文件不都在 git 里，删了无法恢复。
  assert.equal(pack.outDir, 'assets')
  assert.notEqual(pack.clean, true)

  // 未压缩的 runtime.js 是三千多行，code-shape 对 assets/runtime.js 同样限 350 行。
  assert.equal(pack.minify, true)
})

test('bundle config refuses to publish runtime as a standalone SDK', () => {
  const pack = Array.isArray(config.pack) ? config.pack[0] : config.pack
  // 接入点只有页面里的 window.$kxed。产出类型声明或挂第二个全局名等于承诺一份
  // 独立 SDK 的兼容面，而 runtime 不承担这个职责。
  assert.equal(pack.dts, false)
  assert.equal(Object.prototype.hasOwnProperty.call(pack, 'globalName'), false)

  const manifest = JSON.parse(readFileSync(new URL('../../package.json', import.meta.url), 'utf8'))
  assert.equal(manifest.private, true)
  for (const field of ['files', 'types', 'exports']) assert.equal(Object.prototype.hasOwnProperty.call(manifest, field), false)
})
