import { afterEach, expect, it, vi } from 'vite-plus/test'
import { registerPlugin, TestNode } from '#tests/test-node'
import { quantizeSlider, sliderPercent, sliderPlugin } from '../slider'

afterEach(() => {
  vi.unstubAllGlobals()
})

it('sliderPlugin 支持指针拖动、RTL 与键盘操作', () => {
  expect(quantizeSlider(0.30000000004, 0, 1, 0.1)).toBe('0.3')
  expect(sliderPercent(25, 20, 40)).toBe(25)

  const dirs = registerPlugin(sliderPlugin)
  expect(sliderPlugin.name).toBe('kxed:slider')

  let direction = 'ltr'
  vi.stubGlobal('getComputedStyle', () => ({ direction }))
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
  expect(carrier.value).toBe('75')
  expect(slider.styleMap['--kxed-slider-fill']).toBe('75%')
  expect(mark50.dataset.kxedFilled).toBe('true')
  expect(tip.textContent).toBe('75')
  dirs.slider.callback(slider, { type: 'pointerup', target: track, pointerId: 7, clientX: 150 }, '')
  expect(carrier.events.slice(-2)).toStrictEqual(['input', 'change'])

  // 键盘步进与 RTL 反转方向。
  const keyRight = { type: 'keydown', target: thumb, key: 'ArrowRight', preventDefault: vi.fn<() => void>() }
  dirs.slider.callback(slider, keyRight, '')
  expect(carrier.value).toBe('80')
  direction = 'rtl'
  dirs.slider.callback(slider, { type: 'keydown', target: thumb, key: 'ArrowRight', preventDefault: vi.fn<() => void>() }, '')
  expect(carrier.value).toBe('75')
  dirs.slider.callback(slider, { type: 'keydown', target: thumb, key: 'Home', preventDefault: vi.fn<() => void>() }, '')
  expect(carrier.value).toBe('0')
  dirs.slider.callback(slider, { type: 'keydown', target: thumb, key: 'End', preventDefault: vi.fn<() => void>() }, '')
  expect(carrier.value).toBe('100')
})
