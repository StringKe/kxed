import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { test } from 'vite-plus/test'
import config from '../../vite.config.ts'

// pack 的 entry 允许写成字符串、数组或映射，护栏断言的是归一化后的入口集合，不是源码写法，因此改写形式不会绕过它。
function entryList(entry) {
  if (typeof entry === 'string') return [entry]
  if (Array.isArray(entry)) return [...entry]
  return Object.values(entry || {})
}

test('bundle config keeps minified core runtime plus on-demand feature bundles without cleaning assets', () => {
  const packs = Array.isArray(config.pack) ? config.pack : [config.pack]
  assert.ok(packs.length >= 1)
  assert.deepEqual(entryList(packs[0].entry), ['browser/index.ts'])

  for (const pack of packs) {
    // outDir 与仓库内 vendor IIFE、主题 CSS 共用 assets/：clean 为 true 时一次 bundle 就会删掉它们，而这些文件不都在 git 里，删了无法恢复。
    assert.equal(pack.outDir, 'assets')
    assert.notEqual(pack.clean, true)

    // 未压缩产物超过 350 行，code-shape 对 assets/*.js 同样限 350 行。
    assert.equal(pack.minify, true)
  }
})

test('bundle config refuses to publish runtime as a standalone SDK', () => {
  const packs = Array.isArray(config.pack) ? config.pack : [config.pack]
  for (const pack of packs) {
    // 接入点只有页面里的 window.$kxed / window.Kxed。产出类型声明或挂第二个全局名等于承诺一份独立 SDK 的兼容面，而 runtime 不承担这个职责。
    assert.equal(pack.dts, false)
    assert.equal(Object.prototype.hasOwnProperty.call(pack, 'globalName'), false)
  }

  const manifest = JSON.parse(readFileSync(new URL('../../package.json', import.meta.url), 'utf8'))
  assert.equal(manifest.private, true)
  for (const field of ['files', 'types', 'exports']) assert.equal(Object.prototype.hasOwnProperty.call(manifest, field), false)
})
