import { expect, it } from 'vite-plus/test'
import { registerPlugin, TestNode } from '#tests/test-node'
import { composeDateTime, formatTimeValue, isTimeOutOfBounds, temporalPickerPlugin } from '../temporal-picker'

// 时间格子的停靠点由组件写 tabIndex；declare 不生成字段，没写过就仍然是 undefined。
class TimeCell extends TestNode {
  declare tabIndex?: number
}

it('temporalPickerPlugin 处理时间选择的上下限与预设，日期时间模式下拼接日期与时间', () => {
  expect(formatTimeValue(9, 5, 3, false)).toBe('09:05')
  expect(formatTimeValue(9, 5, 3, true)).toBe('09:05:03')
  expect(composeDateTime('2026-09-05T08:00', '2026-01-01', '14:30')).toBe('2026-09-05T14:30')
  expect(composeDateTime('', '2026-09-05', '14:30')).toBe('2026-09-05T14:30')
  expect(isTimeOutOfBounds(7 * 3600, '08:00', '18:00')).toBe(true)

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
  const h08 = new TimeCell('button', ['kxed-time-cell'], { kxedTimePart: 'hour', kxedTimeValue: '08' })
  const m15 = new TimeCell('button', ['kxed-time-cell'], { kxedTimePart: 'minute', kxedTimeValue: '15' })
  const m45 = new TimeCell('button', ['kxed-time-cell'], { kxedTimePart: 'minute', kxedTimeValue: '45' })
  hours.append(h08)
  minutes.append(m15, m45)
  const chip = new TestNode('button', ['kxed-time-preset'], { kxedTimePreset: '13:30' })
  root.append(wrap, hours, minutes, chip)

  // 选 08 时，原本 00 分早于 min=08:30，自动夹紧到 08:30 且 15 分按钮禁用；值进载体，按钮文字同步重画。
  dirs['time-picker'].callback(root, { type: 'click', target: h08 }, '')
  expect(input.value).toBe('08:30')
  expect(text.textContent).toBe('08:30')
  expect(m15.disabled).toBe(true)
  expect(m45.disabled).toBe(false)
  expect(h08.tabIndex).toBe(0)
  expect(m45.tabIndex, '没有选中的分钟时，第一个可用格子是该列的停靠点').toBe(0)
  expect(m15.tabIndex).toBe(-1)

  dirs['time-picker'].callback(root, { type: 'click', target: m45 }, '')
  expect(input.value).toBe('08:45')
  expect(m45.getAttribute('aria-selected')).toBe('true')
  expect(m45.tabIndex).toBe(0)

  dirs['time-picker'].callback(root, { type: 'click', target: chip }, '')
  expect(input.value).toBe('13:30')
  expect(text.textContent).toBe('13:30')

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
  expect(dtInput.value).toBe('2026-09-05T10:15:30')
  expect(dtText.textContent, '日期时间的文字用服务端的显示格式').toBe('2026-09-05 10:15:30')
})

it('清空键把无 page 静态页的值写成空串、回显占位，焦点交回触发按钮', () => {
  const dirs = registerPlugin(temporalPickerPlugin)
  const root = new TestNode('div', ['kxed-date-picker'], { livecellDatePicker: '' })
  const trigger = new TestNode('button', ['kxed-date-input'])
  const text = new TestNode('span', [], { kxedDateText: '', kxedPlaceholder: 'Select date' })
  Object.assign(text.classList, { toggle: (name: string, on: boolean) => (on ? text.classList.add(name) : text.classList.delete(name)) })
  text.textContent = '2026-02-11'
  trigger.append(text)
  const clear = new TestNode('button', ['kxed-date-range-clear'], { kxedTemporalClear: '' })
  const input = new TestNode('input', [], { kxedCarrier: '' })
  input.value = '2026-02-11'
  root.append(trigger, clear, input)

  dirs['date-picker'].callback(root, { type: 'click', target: clear }, '')
  expect(input.value).toBe('')
  expect(text.textContent).toBe('Select date')
  expect(text.classList.has('kxed-date-input-placeholder')).toBe(true)
  expect(trigger.focused).toBe(true)
})
