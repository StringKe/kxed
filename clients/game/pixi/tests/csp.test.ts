import { execFileSync } from 'node:child_process'
import { existsSync, readdirSync, readFileSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { beforeAll, describe, expect, it } from 'vitest'

const testDir = dirname(fileURLToPath(import.meta.url))
const pkgRoot = resolve(testDir, '..')
const distDir = join(pkgRoot, 'dist')

function collectJsFiles(dir: string): string[] {
  const files: string[] = []
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const fullPath = join(dir, entry.name)
    if (entry.isDirectory()) {
      files.push(...collectJsFiles(fullPath))
    } else if (entry.isFile() && /\.(?:m|c)?js$/.test(entry.name)) {
      files.push(fullPath)
    }
  }
  return files
}

function renderUnderStrictCsp(...args: string[]) {
  execFileSync(process.execPath, [
    '--conditions=browser', '--disallow-code-generation-from-strings',
    join(testDir, 'canvas_csp.mjs'), ...args,
  ], { cwd: pkgRoot, stdio: 'pipe' })
}

describe('严格 CSP（禁止 unsafe-eval）兼容', () => {
  beforeAll(() => {
    const tscBin = resolve(pkgRoot, '../node_modules/typescript/bin/tsc')
    const coreRoot = resolve(pkgRoot, '../core')
    if (!existsSync(join(coreRoot, 'dist/index.js'))) {
      execFileSync(process.execPath, [tscBin, '-p', 'tsconfig.build.json'], {
        cwd: coreRoot,
        stdio: 'pipe',
      })
    }
    if (!existsSync(join(distDir, 'stage.js'))) {
      execFileSync(process.execPath, [tscBin, '-p', 'tsconfig.build.json'], {
        cwd: pkgRoot,
        stdio: 'pipe',
      })
    }
  })

  it('构建产物不含 new Function 与 eval(，且 stage.js 显式声明副作用导入与 sideEffects', () => {
    const jsFiles = collectJsFiles(distDir)
    expect(jsFiles.length).toBeGreaterThan(0)

    for (const file of jsFiles) {
      const content = readFileSync(file, 'utf8')
      expect(content, `${file} 不应包含 new Function`).not.toMatch(/\bnew\s+Function\b/)
      expect(content, `${file} 不应包含 eval(`).not.toMatch(/\beval\s*\(/)
    }

    const stageJs = readFileSync(join(distDir, 'stage.js'), 'utf8')
    expect(stageJs).toMatch(/import\s+['"]pixi\.js\/unsafe-eval['"]/)

    const pkg = JSON.parse(readFileSync(join(pkgRoot, 'package.json'), 'utf8')) as {
      sideEffects?: unknown
    }
    expect(pkg.sideEffects).toEqual(['./dist/stage.js'])
  })

  it('未引入 @kxed/game-pixi 时，禁止 eval 环境下 PixiJS Application 初始化会因 unsafe-eval 报错', () => {
    renderUnderStrictCsp('--without-stage')
  })

  it('严格 CSP 下不同分辨率的 Pixi 画布逐帧渲染并保持逻辑尺寸', () => {
    renderUnderStrictCsp()
  })
})
