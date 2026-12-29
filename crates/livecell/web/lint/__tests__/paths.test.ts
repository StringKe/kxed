import { expect, it } from 'vite-plus/test'
import { DOT_PARENT_ESCAPE, PARENT_SEGMENT, RELATIVE_LAYER_SOURCE } from '../paths.ts'

const matched = (pattern: string, specifiers: string[]) => specifiers.filter((specifier) => new RegExp(pattern).test(specifier))

it('任何写法的上级目录段都被认出，名字里带点的文件不算', () => {
  const outside = ['..', '../x', './../x', './a/../x', '../../x']
  expect(matched(PARENT_SEGMENT, [...outside, './x', './..x', '#runtime/dom/node', 'echarts'])).toStrictEqual(outside)
})

it('以 ./ 开头连退两层被认出', () => {
  expect(matched(DOT_PARENT_ESCAPE, ['./../../x', '././../../x', './../x', '../../x', './x'])).toStrictEqual(['./../../x', '././../../x'])
})

it('测试用相对路径引用分层源码被认出，entries 与别名放行', () => {
  const source = ['../../src/runtime/dom/node', '../src/sdk/index', './../../src/components/copy']
  expect(matched(RELATIVE_LAYER_SOURCE, [...source, '../../src/entries/component-bundles.ts', '#runtime/dom/node', './real-browser.ts'])).toStrictEqual(source)
})
