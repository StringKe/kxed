import assert from 'node:assert/strict'
import { test, vi } from 'vite-plus/test'
import { colorPickerPlugin, hexToHsv, hsvToHex, normalizeHex } from '../../src/components/color-picker/color-picker'
import { composeDateTime, formatTimeValue, isTimeOutOfBounds, temporalPickerPlugin } from '../../src/components/date-picker/temporal-picker'
import { numberInputPlugin, stepDecimal } from '../../src/components/number-input/number-input'
import { quantizeSlider, sliderPercent, sliderPlugin } from '../../src/components/slider/slider'

class TestNode {
  constructor(tagName, classes = [], dataset = {}, attrs = {}) {
    this.tagName = tagName.toUpperCase()
    this.classList = new Set(classes)
    this.dataset = { ...dataset }
    this.attributes = { ...attrs }
    this.styleMap = {}
    this.style = {
      backgroundColor: '',
      setProperty: (k, v) => {
        this.styleMap[k] = v
      },
    }
    this.children = []
    this.parentElement = null
    this.value = ''
    this.disabled = false
    this.readOnly = false
    this.textContent = ''
    this.events = []
    this.rect = { left: 0, top: 0, right: 200, width: 200, height: 100 }
    this.captured = []
    this.focused = false
  }
  append(...nodes) {
    for (const node of nodes) {
      node.parentElement = this
      this.children.push(node)
    }
    return this
  }
  setPointerCapture(id) {
    this.captured.push(id)
  }
  focus() {
    this.focused = true
  }
  getBoundingClientRect() {
    return this.rect
  }
  setAttribute(name, value) {
    this.attributes[name] = String(value)
  }
  getAttribute(name) {
    return this.attributes[name] ?? null
  }
  hasAttribute(name) {
    return name in this.attributes || (name.startsWith('data-') && this.dataKey(name) in this.dataset)
  }
  dataKey(attr) {
    return attr.slice(5).replace(/-([a-z])/g, (_, ch) => ch.toUpperCase())
  }
  matches(selector) {
    if (selector.includes(' > ')) {
      const [parentSel, childSel] = selector.split(' > ')
      return Boolean(this.parentElement?.matches(parentSel)) && this.matches(childSel)
    }
    let rest = selector.trim()
    const tag = rest.match(/^[a-z]+/i)?.[0]
    if (tag) {
      if (this.tagName !== tag.toUpperCase()) return false
      rest = rest.slice(tag.length)
    }
    for (const cls of rest.matchAll(/\.([a-z0-9_-]+)/gi)) {
      if (!this.classList.has(cls[1])) return false
    }
    for (const attr of rest.matchAll(/\[([a-z0-9_-]+)(?:="([^"]*)")?\]/gi)) {
      const [, name, expected] = attr
      const val = name.startsWith('data-') ? this.dataset[this.dataKey(name)] : this.attributes[name]
      if (val === undefined) return false
      if (expected !== undefined && val !== expected) return false
    }
    return true
  }
  closest(selector) {
    let cur = this
    while (cur) {
      if (cur.matches(selector)) return cur
      cur = cur.parentElement
    }
    return null
  }
  descendants() {
    return this.children.flatMap((child) => [child, ...child.descendants()])
  }
  querySelectorAll(selector) {
    return this.descendants().filter((el) => el.matches(selector))
  }
  querySelector(selector) {
    return this.querySelectorAll(selector)[0] || null
  }
  dispatchEvent(event) {
    this.events.push(event.type)
    return true
  }
}

function registerPlugin(plugin) {
  vi.stubGlobal('Element', TestNode)
  const map = {}
  plugin.setup({
    directive(name, events, callback) {
      map[name] = { events, callback }
      return () => {}
    },
  })
  return map
}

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

test('temporalPickerPlugin handles TimePicker bounds, presets and DateTimePicker merging', () => {
  assert.equal(formatTimeValue(9, 5, 3, false), '09:05')
  assert.equal(formatTimeValue(9, 5, 3, true), '09:05:03')
  assert.equal(composeDateTime('2026-09-05T08:00', '2026-01-01', '14:30'), '2026-09-05T14:30')
  assert.equal(composeDateTime('', '2026-09-05', '14:30'), '2026-09-05T14:30')
  assert.equal(isTimeOutOfBounds(7 * 3600, '08:00', '18:00'), true)

  const dirs = registerPlugin(temporalPickerPlugin)
  const root = new TestNode('div', ['kxed-time-picker'], {
    livecellTimePicker: '',
    kxedTimeMode: 'time',
    kxedTimeMin: '08:30',
    kxedTimeMax: '18:00',
  })
  const wrap = new TestNode('div', ['kxed-input-wrap'])
  const trigger = new TestNode('button', ['kxed-input', 'kxed-date-input'])
  const text = new TestNode('span', ['kxed-date-input-text'], { kxedDateText: '' })
  trigger.append(text)
  const input = new TestNode('input', [], { kxedCarrier: '' })
  wrap.append(trigger, input)
  const hours = new TestNode('div', ['kxed-time-col-list'])
  const minutes = new TestNode('div', ['kxed-time-col-list'])
  const h08 = new TestNode('button', ['kxed-time-cell'], { kxedTimePart: 'hour', kxedTimeValue: '08' })
  const m15 = new TestNode('button', ['kxed-time-cell'], { kxedTimePart: 'minute', kxedTimeValue: '15' })
  const m45 = new TestNode('button', ['kxed-time-cell'], { kxedTimePart: 'minute', kxedTimeValue: '45' })
  hours.append(h08)
  minutes.append(m15, m45)
  const chip = new TestNode('button', ['kxed-time-preset'], { kxedTimePreset: '13:30' })
  root.append(wrap, hours, minutes, chip)

  // 选 08 时，原本 00 分早于 min=08:30，自动夹紧到 08:30 且 15 分按钮禁用；值进载体，按钮文字同步重画。
  dirs['time-picker'].callback(root, { type: 'click', target: h08 }, '')
  assert.equal(input.value, '08:30')
  assert.equal(text.textContent, '08:30')
  assert.equal(m15.disabled, true)
  assert.equal(m45.disabled, false)
  assert.equal(h08.tabIndex, 0)
  assert.equal(m45.tabIndex, 0, 'no selected minute: the first enabled cell is the column tab stop')
  assert.equal(m15.tabIndex, -1)

  dirs['time-picker'].callback(root, { type: 'click', target: m45 }, '')
  assert.equal(input.value, '08:45')
  assert.equal(m45.getAttribute('aria-selected'), 'true')
  assert.equal(m45.tabIndex, 0)

  dirs['time-picker'].callback(root, { type: 'click', target: chip }, '')
  assert.equal(input.value, '13:30')
  assert.equal(text.textContent, '13:30')

  // DateTimePicker 模式保留日期部分并拼接时分秒。
  const dtRoot = new TestNode('div', ['kxed-date-picker'], {
    livecellTimePicker: '',
    kxedTimeMode: 'datetime',
    kxedDefaultDate: '2026-09-05',
    kxedTimeSeconds: 'true',
  })
  const dtWrap = new TestNode('div', ['kxed-input-wrap'])
  const dtText = new TestNode('span', ['kxed-date-input-text'], { kxedDateText: '' })
  const dtInput = new TestNode('input', [], { kxedCarrier: '' })
  dtInput.value = '2026-09-05T10:15:00'
  dtWrap.append(dtText, dtInput)
  const s30 = new TestNode('button', ['kxed-time-cell'], { kxedTimePart: 'second', kxedTimeValue: '30' })
  dtRoot.append(dtWrap, s30)
  dirs['time-picker'].callback(dtRoot, { type: 'click', target: s30 }, '')
  assert.equal(dtInput.value, '2026-09-05T10:15:30')
  assert.equal(dtText.textContent, '2026-09-05 10:15:30', 'datetime text uses the server display form')
})

test('sliderPlugin and numberInputPlugin support slider pointer drag, RTL, keyboard and decimal-exact NumberInput', () => {
  assert.equal(quantizeSlider(0.30000000004, 0, 1, 0.1), '0.3')
  assert.equal(sliderPercent(25, 20, 40), 25)
  assert.equal(stepDecimal('0.1', 1, '0.2'), '0.3')
  assert.equal(stepDecimal('8.99', 1, '0.01'), '9.00')
  assert.equal(stepDecimal('1.0', -1, '0.1', '0', '10'), '0.9')
  assert.equal(stepDecimal('10', 1, '1', '0', '10'), '10')
  assert.equal(stepDecimal('', 1, '0.5', '2', '10'), '2.0')

  const dirs = { ...registerPlugin(sliderPlugin), ...registerPlugin(numberInputPlugin) }
  assert.equal(sliderPlugin.name, 'kxed:slider')
  assert.equal(numberInputPlugin.name, 'kxed:number-input')

  // Slider LTR + RTL 测试。
  const slider = new TestNode('div', ['kxed-slider-root'], { livecellSlider: '', min: '0', max: '100', step: '5' })
  const carrier = new TestNode('input', ['kxed-slider'], {}, { type: 'hidden' })
  carrier.value = '20'
  const track = new TestNode('div', ['kxed-slider-track'])
  const mark50 = new TestNode('span', ['kxed-slider-mark'], { kxedMarkValue: '50' })
  const thumb = new TestNode('div', ['kxed-slider-thumb'])
  const tip = new TestNode('span', ['kxed-slider-tooltip'])
  thumb.append(tip)
  track.append(mark50, thumb)
  slider.append(carrier, track)

  dirs.slider.callback(slider, { type: 'pointerdown', target: track, pointerId: 7, clientX: 150 }, '')
  assert.equal(carrier.value, '75')
  assert.equal(slider.styleMap['--kxed-slider-fill'], '75%')
  assert.equal(mark50.dataset.kxedFilled, 'true')
  assert.equal(tip.textContent, '75')
  dirs.slider.callback(slider, { type: 'pointerup', target: track, pointerId: 7, clientX: 150 }, '')
  assert.deepEqual(carrier.events.slice(-2), ['input', 'change'])

  // 键盘步进与 RTL 反转方向。
  const keyRight = { type: 'keydown', target: thumb, key: 'ArrowRight', preventDefault: vi.fn() }
  dirs.slider.callback(slider, keyRight, '')
  assert.equal(carrier.value, '80')
  slider.setAttribute('dir', 'rtl')
  dirs.slider.callback(slider, { type: 'keydown', target: thumb, key: 'ArrowRight', preventDefault: vi.fn() }, '')
  assert.equal(carrier.value, '75')
  dirs.slider.callback(slider, { type: 'keydown', target: thumb, key: 'Home', preventDefault: vi.fn() }, '')
  assert.equal(carrier.value, '0')
  dirs.slider.callback(slider, { type: 'keydown', target: thumb, key: 'End', preventDefault: vi.fn() }, '')
  assert.equal(carrier.value, '100')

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
