import { afterEach, expect, it } from 'vite-plus/test'
import { cssMilliseconds } from '../css-time'
import { isRtl } from '../direction'

const style = (value) => ({ getPropertyValue: () => value })
const original = globalThis.getComputedStyle

afterEach(() => {
  globalThis.getComputedStyle = original
})

it('token 缺失或格式错误时，cssMilliseconds 返回调用方给的兜底值', () => {
  expect(cssMilliseconds(style('0.2s'), '--t')).toBe(200)
  expect(cssMilliseconds(style(''), '--t')).toBe(0)
  expect(cssMilliseconds(style(''), '--t', 150)).toBe(150)
  expect(Number.isNaN(cssMilliseconds(style('abc'), '--t', NaN))).toBeTruthy()
})

it('isRtl 读取计算后的 direction', () => {
  globalThis.getComputedStyle = (element) => ({ direction: element.direction })
  expect(isRtl({ direction: 'rtl' })).toBe(true)
  expect(isRtl({ direction: 'ltr' })).toBe(false)
})
