import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

// 把 node_modules 里的上游发布文件复制到 assets/vendor/，字节不改。
// `--check` 只比较不写，用来确认升级后的差异是否符合预期。
// prism.min.js 是 jsDelivr 生成的合并压缩文件，npm 包里没有，仍手工下载。
const root = join(dirname(fileURLToPath(import.meta.url)), '..')
const vendor = join(root, '../assets/vendor')
const modules = join(root, 'node_modules')
const check = process.argv.includes('--check')

const LANGUAGES = ['bash', 'json', 'python', 'rust', 'sql', 'toml', 'yaml']
// Ace 按模块名注册自己，改文件名不影响加载；Jodit 默认主题是 idle_fingers。
const ACE = ['ace', 'mode-html', 'theme-idle_fingers', 'theme-chrome', 'ext-searchbox']
const files: [target: string, source: string, suffix?: string][] = [
  ['alpine-csp.min.js', '@alpinejs/csp/dist/cdn.min.js'],
  ['echarts.min.js', 'echarts/dist/echarts.min.js'],
  ['jodit.min.js', 'jodit/es2021/jodit.min.js'],
  ['jodit.min.css', 'jodit/es2021/jodit.min.css'],
  ...ACE.map((name): [string, string] => [name === 'ace' ? 'ace.min.js' : `ace-${name}.min.js`, `ace-builds/src-min-noconflict/${name}.js`]),
  ...['beautify', 'beautify-css', 'beautify-html'].map((name): [string, string] => [`${name}.js`, `js-beautify/js/lib/${name}.js`]),
  // jsDelivr 的发布物在语言文件末尾多一个换行，保持与摘要表一致。
  ...LANGUAGES.map((name): [string, string, string] => [`prism-${name}.min.js`, `prismjs/components/prism-${name}.min.js`, '\n']),
]

let changed = 0
for (const [target, source, suffix = ''] of files) {
  const data = Buffer.concat([readFileSync(join(modules, source)), Buffer.from(suffix)])
  let current: Buffer | null = null
  try {
    current = readFileSync(join(vendor, target))
  } catch {}
  if (current?.equals(data)) continue
  changed += 1
  console.log(`${check ? '差异' : '更新'} ${target}`)
  if (!check) {
    mkdirSync(vendor, { recursive: true })
    writeFileSync(join(vendor, target), data)
  }
}
console.log(changed === 0 ? `${files.length} 个文件与上游一致` : `${changed} 个文件${check ? '有差异' : '已更新'}`)
if (check && changed > 0) process.exitCode = 1
