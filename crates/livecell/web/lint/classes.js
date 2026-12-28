import { definePlugin, defineRule } from 'vite-plus/lint/plugins'

const GROUPS = ['字段', '构造函数', '方法']
const isFunction = (node) => node?.type === 'ArrowFunctionExpression' || node?.type === 'FunctionExpression'
const isMethod = (member) => member.type.endsWith('MethodDefinition')
const nameOf = (key) => (key?.type === 'PrivateIdentifier' ? `#${key.name}` : (key?.name ?? String(key?.value)))

// 函数字段按方法排；标了类型的是等着被替换的回调，属于状态，按字段排。private 与 # 同等对待，改成 # 之后不用重排。
function rankOf(member) {
  const group = member.kind === 'constructor' ? 1 : isMethod(member) || (isFunction(member.value) && !member.typeAnnotation) ? 2 : 0
  const isPrivate = member.key?.type === 'PrivateIdentifier' || member.accessibility === 'private'
  return { group, isPrivate, order: group * 4 + (isPrivate ? 0 : 2) + (member.static ? 0 : 1) }
}

const describe = ({ static: isStatic }, { group, isPrivate }) => (group === 1 ? GROUPS[1] : `${isPrivate ? '私有' : '公开'}${isStatic ? '静态' : ''}${GROUPS[group]}`)

// 求值时既不读外部状态也没有副作用，放在哪里结果都一样。
const PURE_CLASSES = new Set(['AbortController', 'Map', 'Set', 'WeakMap', 'WeakSet'])
function isPure(node) {
  if (!node || isFunction(node)) return true
  switch (node.type) {
    case 'Literal':
      return true
    case 'Identifier':
      return node.name === 'undefined'
    case 'TSAsExpression':
    case 'TSSatisfiesExpression':
    case 'TSNonNullExpression':
      return isPure(node.expression)
    case 'UnaryExpression':
      return isPure(node.argument)
    case 'TemplateLiteral':
      return node.expressions.length === 0
    case 'ArrayExpression':
      return node.elements.every(isPure)
    case 'ObjectExpression':
      return node.properties.every((property) => property.type === 'Property' && !property.computed && isPure(property.value))
    case 'NewExpression':
      return PURE_CLASSES.has(node.callee.name) && node.arguments.every(isPure)
    default:
      return false
  }
}

// 初始化时可能读写的成员名；返回 null 表示说不准，可能是任何一个。回调也算，因为接收方可能当场调用。
function touchedMembers(node, classNode, visitorKeys) {
  const members = classNode.body.body
  const names = new Set()
  const visit = (current) => {
    if (current.type === 'Super') return false
    if (current.type === 'ThisExpression') {
      const { parent } = current
      if (parent.type !== 'MemberExpression' || parent.computed || (parent.parent.type === 'CallExpression' && parent.parent.callee === parent)) return false
      const name = nameOf(parent.property)
      const declared = members.filter((member) => nameOf(member.key) === name)
      if (declared.some((member) => member.kind === 'get' || member.kind === 'set') || (classNode.superClass && declared.length === 0)) return false
      names.add(name)
      return true
    }
    return (visitorKeys[current.type] ?? []).every((key) => [current[key]].flat().every((child) => !child || visit(child)))
  }
  return visit(node) ? names : null
}

// 前后两个字段对调后，初始化结果是否一定不变。
function canSwap(a, b, classNode, visitorKeys) {
  if (a.static !== b.static) return true
  const [pureA, pureB] = [isPure(a.value), isPure(b.value)]
  if (pureA && pureB) return true
  // 静态初始化可以经类名读到其他静态字段，被调函数里的读取在这里看不到。
  if ((!pureA && !pureB) || a.static) return false
  const [impure, other] = pureA ? [b, a] : [a, b]
  const touched = touchedMembers(impure.value, classNode, visitorKeys)
  return touched !== null && !touched.has(nameOf(other.key))
}

function isFixable(members, ranks, classNode, visitorKeys) {
  // 计算键按书写顺序求值；计算键和生成器跟在没有分号的字段后面还会被并进上一行。
  if (members.some((member) => member.type === 'StaticBlock' || member.computed || member.value?.generator)) return false
  return members.every((a, i) => members.every((b, j) => i >= j || ranks[i].order <= ranks[j].order || isMethod(a) || isMethod(b) || canSwap(a, b, classNode, visitorKeys)))
}

// 同一行后面的注释属于前面的成员。
function endOfLineComments(source, comments, end) {
  for (const comment of comments) {
    if (comment.start < end) continue
    if (!/^[ \t]*$/.test(source.slice(end, comment.start))) break
    end = comment.end
  }
  return end
}

// 每个成员连同它上方的注释整段移动，空行跟着成员走，换组处补一个空行。
function reorder(source, comments, body, ranks) {
  const start = endOfLineComments(source, comments, body.start + 1)
  let end = start
  const chunks = body.body.map((member, index) => {
    const from = end
    end = endOfLineComments(source, comments, member.end)
    const [, lead, text] = /^(?:(\s*)\n)?([^]*)$/.exec(source.slice(from, end))
    const { group, order } = ranks[index]
    // 字段前的空行若只是用来和方法隔开，移进字段区就不再需要。
    const spaced = index === 0 ? group > 0 : (lead ?? '').includes('\n') && (group > 0 || ranks[index - 1].group === 0)
    return { group, order, text, spaced }
  })
  const sorted = chunks.toSorted((a, b) => a.order - b.order)
  const text = sorted.map((chunk, index) => (index > 0 && (chunk.spaced || chunk.group !== sorted[index - 1].group) ? '\n\n' : '\n') + chunk.text).join('')
  return { range: [start, end], text }
}

const memberOrder = defineRule({
  meta: {
    type: 'suggestion',
    fixable: 'code',
    schema: false,
    messages: {
      order: '{{name}}：{{current}}要排在{{previous}}前面。顺序是字段、构造函数、方法，同类里私有在前、公开在后，静态优先',
      manual: '{{name}}：{{current}}要排在{{previous}}前面。这个类重排后初始化结果可能改变，不自动修复；有先后依赖的字段改到构造函数里赋值',
    },
  },
  create(context) {
    const { sourceCode } = context
    return {
      ClassBody(body) {
        const members = body.body
        const ranks = members.map(rankOf)
        const misplaced = members.flatMap((_, index) => (index > 0 && ranks[index].order < ranks[index - 1].order ? [index] : []))
        if (misplaced.length === 0) return
        const fixable = isFixable(members, ranks, body.parent, sourceCode.visitorKeys)
        misplaced.forEach((index, nth) => {
          const [member, previous] = [members[index], members[index - 1]]
          context.report({
            node: member.key ?? member,
            messageId: fixable ? 'order' : 'manual',
            data: { name: member.key ? sourceCode.getText(member.key) : member.type, current: describe(member, ranks[index]), previous: describe(previous, ranks[index - 1]) },
            // 一次重排就修好整个类，多个报告各带一份会互相重叠。
            fix:
              fixable && nth === 0
                ? (fixer) => {
                    const { range, text } = reorder(sourceCode.text, sourceCode.getAllComments(), body, ranks)
                    return fixer.replaceTextRange(range, text)
                  }
                : null,
          })
        })
      },
    }
  },
})

const noPrivateKeyword = defineRule({
  meta: { type: 'suggestion', schema: false, messages: { keyword: '{{name}} 改用 # 私有成员，不写 private' } },
  create(context) {
    const check = (node) => {
      if (node.accessibility !== 'private') return
      const target = node.parameter?.left ?? node.parameter ?? node.key
      context.report({ node: target, messageId: 'keyword', data: { name: target.name ?? context.sourceCode.getText(target) } })
    }
    return {
      PropertyDefinition: check,
      AccessorProperty: check,
      MethodDefinition: check,
      TSAbstractPropertyDefinition: check,
      TSAbstractAccessorProperty: check,
      TSAbstractMethodDefinition: check,
      TSParameterProperty: check,
    }
  },
})

export default definePlugin({ meta: { name: 'classes' }, rules: { 'member-order': memberOrder, 'no-private-keyword': noPrivateKeyword } })
