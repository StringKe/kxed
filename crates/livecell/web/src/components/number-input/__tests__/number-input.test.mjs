import assert from 'node:assert/strict'
import { test, vi } from 'vite-plus/test'
import { registerPlugin, TestNode } from '#tests/test-node'
import { numberInputPlugin, stepDecimal } from '../number-input'

test('numberInputPlugin supports step buttons, keyboard and decimal-exact NumberInput', () => {
  assert.equal(stepDecimal('0.1', 1, '0.2'), '0.3')
  assert.equal(stepDecimal('8.99', 1, '0.01'), '9.00')
  assert.equal(stepDecimal('1.0', -1, '0.1', '0', '10'), '0.9')
  assert.equal(stepDecimal('10', 1, '1', '0', '10'), '10')
  assert.equal(stepDecimal('', 1, '0.5', '2', '10'), '2.0')

  const dirs = registerPlugin(numberInputPlugin)
  assert.equal(numberInputPlugin.name, 'kxed:number-input')

  // NumberInput 步进按钮与 ArrowUp/ArrowDown。
  const numWrap = new TestNode('div', ['kxed-input-wrap'], { livecellNumberInput: '', min: '0', max: '1', step: '0.1' })
  const numInput = new TestNode('input', ['kxed-input'])
  numInput.value = '0.1'
  const up = new TestNode('button', ['kxed-number-step'], { kxedNumberStep: 'up' })
  const down = new TestNode('button', ['kxed-number-step'], { kxedNumberStep: 'down' })
  numWrap.append(numInput, up, down)

  dirs['number-input'].callback(numWrap, { type: 'click', target: up }, '')
  assert.equal(numInput.value, '0.2')
  dirs['number-input'].callback(numWrap, { type: 'click', target: up }, '')
  assert.equal(numInput.value, '0.3')
  dirs['number-input'].callback(numWrap, { type: 'keydown', target: numInput, key: 'ArrowDown', preventDefault: vi.fn() }, '')
  assert.equal(numInput.value, '0.2')
  numInput.readOnly = true
  dirs['number-input'].callback(numWrap, { type: 'click', target: up }, '')
  assert.equal(numInput.value, '0.2')
})
