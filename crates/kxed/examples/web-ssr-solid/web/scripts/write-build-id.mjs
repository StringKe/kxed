import { createHash } from 'node:crypto'
import { readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs'
import { join, relative } from 'node:path'

const distDir = new URL('../dist', import.meta.url).pathname
const ssrPath = join(distDir, 'server', 'ssr.js')
const webDir = join(distDir, 'web')

function sha256File(filePath) {
  return createHash('sha256').update(readFileSync(filePath)).digest('hex')
}

function collectFiles(dir, out = []) {
  for (const entry of readdirSync(dir)) {
    const full = join(dir, entry)
    if (statSync(full).isDirectory()) {
      collectFiles(full, out)
    } else {
      out.push(full)
    }
  }
  return out
}

const ssrSha256 = sha256File(ssrPath)
const files = {
  'server/ssr.js': ssrSha256,
}

for (const file of collectFiles(webDir).sort()) {
  const rel = relative(distDir, file).split('\\').join('/')
  files[rel] = sha256File(file)
}

const manifest = {
  buildId: ssrSha256.slice(0, 16),
  ssrSha256,
  files,
}

writeFileSync(join(distDir, 'server', 'build-id'), JSON.stringify(manifest, null, 2))
console.log(`wrote dist/server/build-id (buildId=${manifest.buildId})`)
