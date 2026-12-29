import { afterEach, expect, it, vi } from 'vite-plus/test'
import { fake } from '#tests/fake'
import { cssMilliseconds } from '../css-time'
import { isRtl } from '../direction'

const style = (value: string) => fake<CSSStyleDeclaration>({ getPropertyValue: () => value })
const original = globalThis.getComputedStyle

afterEach(() => {
  vi.stubGlobal('getComputedStyle', original)
})

it('token 缺失或格式错误时，cssMilliseconds 返回调用方给的兜底值', () => {
  expect(cssMilliseconds(style('0.2s'), '--t')).toBe(200)
  expect(cssMilliseconds(style(''), '--t')).toBe(0)
  expect(cssMilliseconds(style(''), '--t', 150)).toBe(150)
  expect(Number.isNaN(cssMilliseconds(style('abc'), '--t', NaN))).toBeTruthy()
})

it('isRtl 读取计算后的 direction', () => {
  vi.stubGlobal('getComputedStyle', (element: { direction: string }) => ({ direction: element.direction }))
  const element = (direction: string) => {
    const part = { nodeType: 1, direction }
    return fake<Element>(part)
  }
  expect(isRtl(element('rtl'))).toBe(true)
  expect(isRtl(element('ltr'))).toBe(false)
})
