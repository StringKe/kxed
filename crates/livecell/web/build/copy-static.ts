import { copyFileSync, existsSync, readdirSync } from 'node:fs'
import { basename, dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { BUNDLES } from './bundles.ts'

// 把手写的样式、脚本与图标逐字节复制到 ../assets，Rust 从那里读取全部前端文件。
const web = join(dirname(fileURLToPath(import.meta.url)), '..')
const assets = join(web, '../assets')
const visible = (directory: string) => readdirSync(directory).filter((name) => !name.startsWith('.'))

const owners = new Map<string, string>(BUNDLES.flatMap(([entry, name]) => [name, `${name}.map`].map((output): [string, string] => [output, entry])))
const copies: [source: string, name: string][] = []
// 样式按所属模块分散在 src 各目录，assets 里按文件名摊平。
const styles = readdirSync(join(web, 'src'), { recursive: true })
  .map(String)
  .filter((path) => path.endsWith('.css') && !path.split(/[\\/]/).some((part) => part === '__tests__' || part === 'node_modules' || part.startsWith('.')))
  .map((path) => `src/${path}`)
// src/scripts 放需要原样下发的手写脚本，没有这类脚本时目录不存在。
const others = ['src/scripts', 'src/static'].filter((directory) => existsSync(join(web, directory))).flatMap((directory) => visible(join(web, directory)).map((name) => `${directory}/${name}`))
for (const source of [...styles, ...others]) {
  const name = basename(source)
  if (owners.has(name)) throw new Error(`assets/${name} 有两个来源：${owners.get(name)} 与 ${source}`)
  owners.set(name, source)
  copies.push([source, name])
}

// assets 只放产物：没有来源的文件要么是源文件丢了，要么是删掉源文件后忘了删副本，两种都不会体现在重新打包后的差异里。
const orphans = visible(assets).filter((name) => name !== 'vendor' && !owners.has(name))
if (orphans.length > 0) throw new Error(`assets 里的文件在 web/src 没有来源：${orphans.join('、')}`)

for (const [source, name] of copies) copyFileSync(join(web, source), join(assets, name))
console.log(`${copies.length} 个手写文件已复制到 assets`)
