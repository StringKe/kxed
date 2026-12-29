import { copyFileSync, existsSync, readdirSync } from 'node:fs'
import path from 'node:path'
import { BUNDLES } from './bundles.ts'

// 把手写的样式、脚本与图标逐字节复制到 ../assets，Rust 从那里读取全部前端文件。
const web = path.join(import.meta.dirname, '..')
const assets = path.join(web, '../assets')
const visible = (directory: string) => readdirSync(directory).filter((name) => !name.startsWith('.'))

function main() {
  const owners = new Map<string, string>(BUNDLES.flatMap(([entry, name]) => [name, `${name}.map`].map((output): [string, string] => [output, entry])))
  const copies: [source: string, name: string][] = []
  // 样式按所属模块分散在 src 各目录，assets 里按文件名摊平。
  const styles = readdirSync(path.join(web, 'src'), { recursive: true })
    .map(String)
    .filter((file) => file.endsWith('.css') && !file.split(/[\\/]/).some((part) => part === '__tests__' || part === 'node_modules' || part.startsWith('.')))
    .map((file) => `src/${file}`)
  // src/scripts 放需要原样下发的手写脚本，没有这类脚本时目录不存在。
  const others = ['src/scripts', 'src/static'].filter((directory) => existsSync(path.join(web, directory))).flatMap((directory) => visible(path.join(web, directory)).map((name) => `${directory}/${name}`))
  for (const source of [...styles, ...others]) {
    const name = path.basename(source)
    if (owners.has(name)) throw new Error(`assets/${name} 有两个来源：${owners.get(name)} 与 ${source}`)
    owners.set(name, source)
    copies.push([source, name])
  }

  // assets 只放产物：没有来源的文件要么是源文件丢了，要么是删掉源文件后忘了删副本，两种都不会体现在重新打包后的差异里。
  const orphans = visible(assets).filter((name) => name !== 'vendor' && !owners.has(name))
  if (orphans.length > 0) throw new Error(`assets 里的文件在 web/src 没有来源：${orphans.join('、')}`)

  for (const [source, name] of copies) copyFileSync(path.join(web, source), path.join(assets, name))
  console.log(`${copies.length} 个手写文件已复制到 assets`)
}

if (import.meta.main) main()
