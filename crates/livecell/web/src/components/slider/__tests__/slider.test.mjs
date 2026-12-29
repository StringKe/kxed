import assert from 'node:assert/strict'
import { afterEach, test, vi } from 'vite-plus/test'
import { registerPlugin, TestNode } from '#tests/test-node'
import { quantizeSlider, sliderPercent, sliderPlugin } from '../slider'

afterEach(() => {
  vi.unstubAllGlobals()
})

test('sliderPlugin supports slider pointer drag, RTL and keyboard', () => {
  assert.equal(quantizeSlider(0.30000000004, 0, 1, 0.1), '0.3')
  assert.equal(sliderPercent(25, 20, 40), 25)

  const dirs = registerPlugin(sliderPlugin)
  assert.equal(sliderPlugin.name, 'kxed:slider')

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
  direction = 'rtl'
  dirs.slider.callback(slider, { type: 'keydown', target: thumb, key: 'ArrowRight', preventDefault: vi.fn() }, '')
  assert.equal(carrier.value, '75')
  dirs.slider.callback(slider, { type: 'keydown', target: thumb, key: 'Home', preventDefault: vi.fn() }, '')
  assert.equal(carrier.value, '0')
  dirs.slider.callback(slider, { type: 'keydown', target: thumb, key: 'End', preventDefault: vi.fn() }, '')
  assert.equal(carrier.value, '100')
})
