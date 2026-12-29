import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { registerPlugin, TestNode } from '#tests/test-node'
import { colorPickerPlugin, hexToHsv, hsvToHex, normalizeHex } from '../color-picker'

test('HSV <-> HEX conversion and hex normalization stay accurate', () => {
  assert.equal(normalizeHex('#ABC'), '#aabbcc')
  assert.equal(normalizeHex('  #228BE6 '), '#228be6')
  assert.equal(normalizeHex('not-hex'), null)
  const hsv = hexToHsv('#ff0000')
  assert.deepEqual(hsv, { h: 0, s: 100, v: 100 })
  assert.equal(hsvToHex(0, 100, 100), '#ff0000')
  assert.equal(hsvToHex(120, 100, 100), '#00ff00')
  assert.equal(hsvToHex(240, 100, 100), '#0000ff')
  assert.equal(hsvToHex(210, 0, 100), '#ffffff')
  assert.equal(hsvToHex(210, 80, 0), '#000000')
})

test('colorPickerPlugin handles color swatches, 2D saturation drag, hue slider and preserves hue at black', () => {
  const dirs = registerPlugin(colorPickerPlugin)
  assert.equal(colorPickerPlugin.name, 'kxed:color-picker')
  const root = new TestNode('div', ['kxed-color-picker'], { livecellColorPicker: '', kxedHue: '180', kxedSat: '50', kxedVal: '50' })
  const preview = new TestNode('span', ['kxed-color-swatch'], { kxedColorPreview: '' })
  const input = new TestNode('input', ['kxed-input', 'kxed-color-input'])
  const sat = new TestNode('div', ['kxed-color-saturation'], { kxedColorSat: '' })
  const hue = new TestNode('div', ['kxed-color-hue'], { kxedColorHue: '' })
  const swatch = new TestNode('button', ['kxed-color-swatch-item'], { kxedColorSwatch: '#228be6' })
  root.append(preview, input, sat, hue, swatch)

  dirs['color-picker'].callback(root, { type: 'click', target: swatch }, '')
  assert.equal(input.value, '#228be6')
  assert.equal(preview.style.backgroundColor, '#228be6')
  assert.equal(swatch.getAttribute('aria-pressed'), 'true')
  assert.deepEqual(input.events.slice(-2), ['input', 'change'])

  // 拖动色相滑轨到中点（180 度）再拖动色板到纯黑底部，冒泡的 input 事件不把色相重置为 0。
  dirs['color-picker'].callback(root, { type: 'pointerdown', target: hue, pointerId: 1, clientX: 100, clientY: 5 }, '')
  dirs['color-picker'].callback(root, { type: 'pointerup', target: hue, pointerId: 1, clientX: 100, clientY: 5 }, '')
  assert.equal(root.dataset.kxedHue, '180')

  dirs['color-picker'].callback(root, { type: 'pointerdown', target: sat, pointerId: 2, clientX: 200, clientY: 100 }, '')
  dirs['color-picker'].callback(root, { type: 'pointerup', target: sat, pointerId: 2, clientX: 200, clientY: 100 }, '')
  assert.equal(input.value, '#000000')
  dirs['color-picker'].callback(root, { type: 'input', target: input }, '')
  assert.equal(root.dataset.kxedHue, '180')

  // 手动输入 3 位 HEX 反向同步预览。
  input.value = '#0f0'
  dirs['color-picker'].callback(root, { type: 'input', target: input }, '')
  assert.equal(preview.style.backgroundColor, '#00ff00')
})
