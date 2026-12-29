import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { DOT_PARENT_ESCAPE, PARENT_SEGMENT, RELATIVE_LAYER_SOURCE } from '../paths.ts'

const matched = (pattern, specifiers) => specifiers.filter((specifier) => new RegExp(pattern).test(specifier))

test('任何写法的上级目录段都被认出，名字里带点的文件不算', () => {
  const outside = ['..', '../x', './../x', './a/../x', '../../x']
  assert.deepEqual(matched(PARENT_SEGMENT, [...outside, './x', './..x', '#runtime/dom/node', 'echarts']), outside)
})

test('以 ./ 开头连退两层被认出', () => {
  assert.deepEqual(matched(DOT_PARENT_ESCAPE, ['./../../x', '././../../x', './../x', '../../x', './x']), ['./../../x', '././../../x'])
})

test('测试用相对路径引用分层源码被认出，entries 与别名放行', () => {
  const source = ['../../src/runtime/dom/node', '../src/sdk/index', './../../src/components/copy']
  assert.deepEqual(matched(RELATIVE_LAYER_SOURCE, [...source, '../../src/entries/component-bundles.ts', '#runtime/dom/node', './real-browser.mjs']), source)
})
