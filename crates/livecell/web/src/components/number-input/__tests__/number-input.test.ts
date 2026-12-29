import { expect, it, vi } from 'vite-plus/test'
import { registerPlugin, TestNode } from '#tests/test-node'
import { numberInputPlugin, stepDecimal } from '../number-input'

it('numberInputPlugin 支持步进按钮与键盘，NumberInput 按十进制精确加减', () => {
  expect(stepDecimal('0.1', 1, '0.2')).toBe('0.3')
  expect(stepDecimal('8.99', 1, '0.01')).toBe('9.00')
  expect(stepDecimal('1.0', -1, '0.1', '0', '10')).toBe('0.9')
  expect(stepDecimal('10', 1, '1', '0', '10')).toBe('10')
  expect(stepDecimal('', 1, '0.5', '2', '10')).toBe('2.0')

  const dirs = registerPlugin(numberInputPlugin)
  expect(numberInputPlugin.name).toBe('kxed:number-input')

  // NumberInput 步进按钮与 ArrowUp/ArrowDown。
  const numWrap = new TestNode('div', ['kxed-input-wrap'], { livecellNumberInput: '', min: '0', max: '1', step: '0.1' })
  const numInput = new TestNode('input', ['kxed-input'])
  numInput.value = '0.1'
  const up = new TestNode('button', ['kxed-number-step'], { kxedNumberStep: 'up' })
  const down = new TestNode('button', ['kxed-number-step'], { kxedNumberStep: 'down' })
  numWrap.append(numInput, up, down)

  dirs['number-input'].callback(numWrap, { type: 'click', target: up }, '')
  expect(numInput.value).toBe('0.2')
  dirs['number-input'].callback(numWrap, { type: 'click', target: up }, '')
  expect(numInput.value).toBe('0.3')
  dirs['number-input'].callback(numWrap, { type: 'keydown', target: numInput, key: 'ArrowDown', preventDefault: vi.fn<() => void>() }, '')
  expect(numInput.value).toBe('0.2')
  numInput.readOnly = true
  dirs['number-input'].callback(numWrap, { type: 'click', target: up }, '')
  expect(numInput.value).toBe('0.2')
})
