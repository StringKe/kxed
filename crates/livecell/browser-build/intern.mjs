import { RolldownMagicString } from 'rolldown'
import { parseAst } from 'vite-plus'

// 在压缩器分配短变量名之前共享高频字符串。属性名本身保持原样，DOM 和外部插件不需要同一张改名表。
export function internProperties(minSaving = 30) {
  return {
    name: 'kxed-intern-properties',
    renderChunk(code, chunk, options) {
      if (options.format !== 'iife' || !options.minify) return
      const program = parseAst(code)
      const call = program.body[0]?.expression
      if (program.body.length !== 1 || call?.type !== 'CallExpression') return
      const fn = call.callee
      if (!['FunctionExpression', 'ArrowFunctionExpression'].includes(fn.type) || fn.body.type !== 'BlockStatement') return

      const names = new Set()
      const groups = new Map()
      function collect(value, start, end, member) {
        if (start < fn.body.start || value.length < 3 || value === '__proto__') return
        if (!groups.has(value)) groups.set(value, [])
        groups.get(value).push({ start, end, member })
      }

      let dynamicScope = false
      function visit(node, parent) {
        if (!node || typeof node !== 'object') return
        if (Array.isArray(node)) {
          for (const child of node) visit(child, parent)
          return
        }
        if (node.type === 'Identifier') names.add(node.name)
        if (node.type === 'WithStatement' || (node.type === 'CallExpression' && node.callee.name === 'eval')) dynamicScope = true
        if (node.type === 'MemberExpression' && !node.computed && node.property.type === 'Identifier' && code[node.property.start - 1] === '.') {
          const { name, start, end } = node.property
          collect(name, node.optional ? start : start - 1, end, true)
        } else if (parent && parent.key !== node && parent.operator !== 'delete') {
          if (node.type === 'Literal' && typeof node.value === 'string' && parent.type !== 'ExpressionStatement') collect(node.value, node.start, node.end, false)
          if (node.type === 'TemplateLiteral' && !node.expressions.length && parent.type !== 'TaggedTemplateExpression') collect(node.quasis[0].value.cooked, node.start, node.end, false)
        }
        for (const child of Object.values(node)) visit(child, node)
      }
      visit(fn)
      if (dynamicScope) return

      // 别名按压缩后的两个字符估算，成员访问还要计入方括号。低收益替换会增加压缩传输体积。
      const candidates = []
      for (const [value, sites] of groups) {
        if (sites.length < 2) continue
        const literal = JSON.stringify(value)
        const saving = sites.reduce((n, site) => n + site.end - site.start - (site.member ? 4 : 2), 0) - (4 + Buffer.byteLength(literal))
        if (saving > minSaving) candidates.push({ literal, sites, saving })
      }
      if (!candidates.length) return
      const edits = new RolldownMagicString(code)
      const declarations = []
      let index = 0
      for (const { literal, sites } of candidates.sort((a, b) => b.saving - a.saving)) {
        let id
        do {
          id = '$kxIntern' + index++
        } while (names.has(id))
        declarations.push(`${id}=${literal}`)
        for (const { start, end, member } of sites) edits.overwrite(start, end, member ? `[${id}]` : ` ${id} `)
      }
      const first = fn.body.body.find((statement) => statement.directive === undefined)
      edits.appendLeft(first.start, `const ${declarations.join(',')};`)
      return { code: edits.toString(), map: edits.generateMap({ hires: true, source: chunk.fileName }).toString() }
    },
  }
}
