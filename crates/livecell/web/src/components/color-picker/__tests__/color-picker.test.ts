import { expect, it } from 'vite-plus/test'
import { registerPlugin, TestNode } from '#tests/test-node'
import { colorPickerPlugin, hexToHsv, hsvToHex, normalizeHex } from '../color-picker'

it('HSV 与 HEX 互转、HEX 归一化的结果准确', () => {
  expect(normalizeHex('#ABC')).toBe('#aabbcc')
  expect(normalizeHex('  #228BE6 ')).toBe('#228be6')
  expect(normalizeHex('not-hex')).toBe(null)
  const hsv = hexToHsv('#ff0000')
  expect(hsv).toStrictEqual({ h: 0, s: 100, v: 100 })
  expect(hsvToHex(0, 100, 100)).toBe('#ff0000')
  expect(hsvToHex(120, 100, 100)).toBe('#00ff00')
  expect(hsvToHex(240, 100, 100)).toBe('#0000ff')
  expect(hsvToHex(210, 0, 100)).toBe('#ffffff')
  expect(hsvToHex(210, 80, 0)).toBe('#000000')
})

it('colorPickerPlugin 处理色块点击、饱和度面板与色相滑轨拖动，拖到纯黑时保留色相', () => {
  const dirs = registerPlugin(colorPickerPlugin)
  expect(colorPickerPlugin.name).toBe('kxed:color-picker')
  const root = new TestNode('div', ['kxed-color-picker'], { livecellColorPicker: '', kxedHue: '180', kxedSat: '50', kxedVal: '50' })
  const preview = new TestNode('span', ['kxed-color-swatch'], { kxedColorPreview: '' })
  const input = new TestNode('input', ['kxed-input', 'kxed-color-input'])
  const sat = new TestNode('div', ['kxed-color-saturation'], { kxedColorSat: '' })
  const hue = new TestNode('div', ['kxed-color-hue'], { kxedColorHue: '' })
  const swatch = new TestNode('button', ['kxed-color-swatch-item'], { kxedColorSwatch: '#228be6' })
  root.append(preview, input, sat, hue, swatch)

  dirs['color-picker'].callback(root, { type: 'click', target: swatch }, '')
  expect(input.value).toBe('#228be6')
  expect(preview.style.backgroundColor).toBe('#228be6')
  expect(swatch.getAttribute('aria-selected')).toBe('true')
  expect(input.events.slice(-2)).toStrictEqual(['input', 'change'])

  // 拖动色相滑轨到中点（180 度）再拖动色板到纯黑底部，冒泡的 input 事件不把色相重置为 0。
  dirs['color-picker'].callback(root, { type: 'pointerdown', target: hue, pointerId: 1, clientX: 100, clientY: 5 }, '')
  dirs['color-picker'].callback(root, { type: 'pointerup', target: hue, pointerId: 1, clientX: 100, clientY: 5 }, '')
  expect(root.dataset.kxedHue).toBe('180')

  dirs['color-picker'].callback(root, { type: 'pointerdown', target: sat, pointerId: 2, clientX: 200, clientY: 100 }, '')
  dirs['color-picker'].callback(root, { type: 'pointerup', target: sat, pointerId: 2, clientX: 200, clientY: 100 }, '')
  expect(input.value).toBe('#000000')
  dirs['color-picker'].callback(root, { type: 'input', target: input }, '')
  expect(root.dataset.kxedHue).toBe('180')

  // 手动输入 3 位 HEX 反向同步预览。
  input.value = '#0f0'
  dirs['color-picker'].callback(root, { type: 'input', target: input }, '')
  expect(preview.style.backgroundColor).toBe('#00ff00')
})
