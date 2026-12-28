import { defineConfig } from 'vite-plus'
import type { OxlintOverride } from 'vite-plus/lint'
import { BUNDLES } from './build/bundles.ts'

// 依赖方向：shell -> patterns -> components -> runtime、foundation，sdk 只引用 runtime。
// 规则按导入语句里的字符串匹配；绕过 index.ts 的别名解析不到文件，由类型检查报错。
const deny = (regex: string, message: string) => ({ regex, message })
const layer = (file: string, ...patterns: object[]): OxlintOverride => ({ files: [file], rules: { 'no-restricted-imports': ['error', { patterns }] } })

const ALIAS = deny('^\\.\\.', '跨目录写 # 别名')
const ABOVE = {
  foundation: deny('^#(runtime|components|patterns|shell|sdk)(/|$)', 'foundation 不引用其他层'),
  runtime: deny('^#(components|patterns|shell|sdk)(/|$)', 'runtime 不引用上层'),
  components: deny('^#(patterns|shell|sdk)(/|$)', '组件不引用上层，也不引用 sdk'),
  patterns: deny('^#(shell|sdk)(/|$)', 'patterns 不引用外壳与 sdk'),
  shell: deny('^#sdk(/|$)', '外壳不引用 sdk'),
  sdk: deny('^#(components|patterns|shell)/', 'sdk 只引用 runtime'),
}

// oxlint 的 regex 不支持前瞻，写了也不报错，只是永远不匹配；例外只能用 group 加 !。
const sibling = (...except: string[]) => ({
  group: ['#components/*', ...except.map((name) => `!#components/${name}`)],
  message: '组件之间不互相引用；确实需要时登记到 COMPONENT_DEPS',
})
const COMPONENT_DEPS: Record<string, string[]> = {
  // 编辑器贴图与上传字段用同一套类型和大小校验。
  'src/components/rich-text/images.ts': ['upload'],
  // 单元格复制与复制按钮用同一套剪贴板写入和反馈。
  'src/components/table/table-grid.ts': ['copy'],
}

export default defineConfig({
  fmt: {
    printWidth: 320,
    semi: false,
    singleQuote: true,
    // 样式与手写脚本逐字节复制到 ../assets，格式化会改变下发内容和资源地址里的哈希。
    // Markdown 由 docs-check 管：它要求「不编译」注释紧贴代码围栏，格式化器会在两者之间插空行。
    ignorePatterns: ['src/styles/**', 'src/scripts/**', 'node_modules/**', '**/*.md'],
  },
  lint: {
    ignorePatterns: ['src/styles/**', 'node_modules/**'],
    // 写了 plugins 会覆盖默认集合，前三个就是默认集合。
    plugins: ['typescript', 'unicorn', 'oxc', 'import'],
    jsPlugins: ['./lint/layers.js'],
    // typeCheck 按 tsconfig.json（strict）检查 src 与 build 下的 .ts，需与 typeAware 同时开启。
    options: { typeAware: true, typeCheck: true },
    rules: {
      // 默认忽略类型导入，只由类型构成的循环会漏掉。
      'import/no-cycle': ['error', { ignoreTypes: false }],
      'import/no-duplicates': ['error', { preferInline: true }],
      'typescript/consistent-type-imports': 'error',
      'typescript/explicit-member-accessibility': ['error', { accessibility: 'no-public' }],
      'typescript/no-floating-promises': 'error',
      'unicorn/filename-case': 'error',
    },
    // 后一条会整个替换前一条里的同名规则，不会合并：每个文件只受命中的最后一条 no-restricted-imports 约束。
    overrides: [
      // Alpine 调方法时把 this 绑到求值元素的合并作用域，嵌套组件的同名状态会遮住本组件；组件在 init 里记下自己根元素上的 this，后续方法都经它读写。
      { files: ['src/components/**', 'src/patterns/**', 'src/shell/**'], rules: { 'typescript/no-this-alias': 'off' } },
      { files: ['src/**/*.ts', 'build/**/*.ts'], rules: { 'typescript/unbound-method': 'error' } },
      layer('src/foundation/**/*.ts', ALIAS, ABOVE.foundation),
      layer('src/runtime/**/*.ts', ALIAS, ABOVE.runtime),
      layer('src/components/**/*.ts', ALIAS, ABOVE.components, sibling()),
      layer('src/patterns/**/*.ts', ALIAS, ABOVE.patterns),
      layer('src/shell/**/*.ts', ALIAS, ABOVE.shell),
      layer('src/sdk/**/*.ts', ALIAS, ABOVE.sdk),
      layer('src/entries/**/*.ts', ALIAS),
      ...Object.entries(COMPONENT_DEPS).flatMap(([file, deps]): OxlintOverride[] => [layer(file, ALIAS, ABOVE.components, sibling(...deps)), { files: [file], rules: { 'layers/used-exception': ['error', deps.map((name) => `#components/${name}`)] } }]),
      // entries 没有别名，测试引用它只能写相对路径。
      layer('src/**/__tests__/**', { group: ['../../**', '!../../**/entries/*'], message: '出了被测目录就写 # 别名' }),
    ],
  },
  // 核心 runtime.js 与按需功能包共用同一套 IIFE 打包规则：不发布独立 SDK、不产出 dts，也不开启 clean 以免删掉同目录 vendor 与 CSS。
  pack: BUNDLES.map(([entry, fileName]) => ({
    entry,
    format: 'iife' as const,
    platform: 'browser' as const,
    target: 'es2022' as const,
    dts: false,
    sourcemap: true,
    minify: true,
    clean: false,
    hash: false,
    // 别名拼错时打包器只警告，并把它当成外部依赖打出坏包。
    failOnWarn: true,
    outDir: '../assets',
    outputOptions: (options) => ({
      ...options,
      comments: false,
      entryFileNames: fileName,
    }),
  })),
  test: {
    include: ['src/**/__tests__/**/*.test.mjs', 'tests/integration/**/*.test.mjs'],
    hookTimeout: 60_000,
    maxWorkers: 6,
  },
  run: {
    tasks: {
      // 产物在本包之外，任务缓存不能声明它，每次都重新打包和复制。
      bundle: { command: 'vp pack && node build/copy-static.mjs', cache: false },
    },
  },
})
