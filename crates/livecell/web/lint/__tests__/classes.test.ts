import { RuleTester } from 'vite-plus/lint/plugins-dev'
import { describe, it } from 'vite-plus/test'
import classes from '../classes.ts'

RuleTester.describe = describe
RuleTester.it = it

const ts = (name: string, code: string) => ({ name, code, filename: 'a.ts' })
const body = (...lines: string[]) => `class A {\n${lines.map((line) => (line ? `  ${line}\n` : '\n')).join('')}}\n`
const order = { messageId: 'order' }
const manual = { messageId: 'manual' }

// 每项：名称、报错数、原文、修复结果。
const FIXED: [string, number, string, string][] = [
  [
    '字段、构造函数、方法依次排列，私有在前，静态优先',
    6,
    body('run() {}', '', '#step() {}', '', 'constructor() {}', '', 'name = 1', 'static LIMIT = 2', '#count = 0', 'static #shared = 3'),
    body('static #shared = 3', '#count = 0', 'static LIMIT = 2', 'name = 1', '', 'constructor() {}', '', '#step() {}', '', 'run() {}'),
  ],
  ['还没改成 # 的 private 也排在前面', 1, body('open = false', 'private timer = 0'), body('private timer = 0', 'open = false')],
  ['函数字段按方法排', 1, body('#onKey = () => this.close()', '#open = false', '', 'close() {}'), body('#open = false', '', '#onKey = () => this.close()', '', 'close() {}')],
  ['注释跟着成员走', 1, body('/** 说明 */', '// 上方', 'run() {} // 行尾', '', '// 分组说明', '', '// 计数', '#count = 0 // 从 0 开始'), body('// 分组说明', '', '// 计数', '#count = 0 // 从 0 开始', '', '/** 说明 */', '// 上方', 'run() {} // 行尾')],
  ['类名后面的注释留在原处', 1, 'class A { // 类说明\n  b = 1\n  #a = 2\n}\n', 'class A { // 类说明\n  #a = 2\n  b = 1\n}\n'],
  ['装饰器跟着成员走', 1, body('@log', 'run() {}', '', '@state()', '// 状态', 'open = false'), body('@state()', '// 状态', 'open = false', '', '@log', 'run() {}')],
  ['重载签名保持相对顺序', 1, body('on(name: string): void', 'on(name: number): void', 'on(name: unknown) {}', '', '#off(name: string): void', '#off(name: unknown) {}'), body('#off(name: string): void', '#off(name: unknown) {}', '', 'on(name: string): void', 'on(name: number): void', 'on(name: unknown) {}')],
  ['有副作用的字段可以越过无关的常量', 1, body('open = false', '#root = create(this.base)', 'base = 1'), body('#root = create(this.base)', 'open = false', 'base = 1')],
]

const UNFIXED = [
  ['后面的字段读前面的字段', body('base = 1', '#copy = this.base')],
  ['回调里读前面的字段', body('base = 1', '#copy = create(() => this.base)')],
  ['初始化调用了自己的方法', body('base = 1', '#copy = this.read()', '', 'read() {}')],
  ['初始化读了自己的 getter', body('base = 1', '#copy = this.current', '', 'get current() {}')],
  ['初始化把 this 交了出去', body('base = 1', '#copy = create(this)')],
  ['当场调用函数字段', body('#make = () => 1', '#value = this.#make()')],
  ['两个字段都有副作用', body('a = next()', '#b = next()')],
  ['静态字段经被调函数读到另一个静态字段', body('static a = 1', 'static #b = read()')],
  ['父类成员可能读到本类字段', `class A extends B {\n  base = 1\n  #copy = this.inherited\n}\n`],
  ['静态块', body('b = 1', 'static {}', '#a = 1')],
  ['计算键', body('[key()] = 1', '#a = 1')],
]

new RuleTester().run('member-order', classes.rules['member-order'], {
  valid: [
    // 修复结果本身不再报错，重复修复没有变化。
    ...FIXED.map(([name, , , output]) => ts(`${name}：修复后不再报错`, output)),
    ts('空类', 'class A {}\n'),
    ts('标了类型的回调按字段排', body('#record: () => void = () => {}', '#count = 0', '', 'constructor() {}')),
    ts('合规顺序里的字段依赖不报', body('#base = 1', 'copy = this.#base')),
  ],
  invalid: [...FIXED.map(([name, count, code, output]) => ({ ...ts(name, code), output, errors: Array.from({ length: count }, () => order) })), ...UNFIXED.map(([name, code]) => ({ ...ts(`只报告：${name}`, code), output: null, errors: [manual] }))],
})

new RuleTester().run('no-private-keyword', classes.rules['no-private-keyword'], {
  valid: [ts('# 私有成员', body('#a = 1', 'b = 2', '', 'constructor(options: object) {}', '', '#run() {}'))],
  invalid: [
    {
      ...ts('成员、访问器与构造参数逐个报出', body('private a = 1', 'private static b = 2', '', 'constructor(private c: string, private readonly d = 1, readonly e = 2) {}', '', 'private get f() { return 1 }', '', 'private run() {}')),
      errors: ['a', 'b', 'c', 'd', 'f', 'run'].map((name) => ({ messageId: 'keyword', data: { name } })),
    },
  ],
})
