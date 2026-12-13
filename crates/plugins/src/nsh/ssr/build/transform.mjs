import ts from "typescript";

const MODULE = "kxed/nsh";

function resolveBinding(file) {
  const options = {
    jsx: ts.JsxEmit.Preserve, noLib: true, noResolve: true, allowJs: true,
    target: ts.ScriptTarget.Latest, types: [],
  };
  const host = ts.createCompilerHost(options);
  host.getSourceFile = name => name === file.fileName ? file : undefined;
  host.fileExists = name => name === file.fileName;
  host.readFile = () => undefined;
  const checker = ts.createProgram([file.fileName], options, host).getTypeChecker();
  return node => {
    const symbol = ts.isShorthandPropertyAssignment(node.parent)
      ? checker.getShorthandAssignmentValueSymbol(node.parent)
      : checker.getSymbolAtLocation(node);
    return symbol?.declarations?.[0];
  };
}

function member(node) {
  if (ts.isPropertyAccessExpression(node)) return node.name.text;
  if (ts.isElementAccessExpression(node) && ts.isStringLiteralLike(node.argumentExpression)) {
    return node.argumentExpression.text;
  }
}

export function verifyServerBundle(source) {
  const file = ts.createSourceFile("bundle.js", source, ts.ScriptTarget.Latest, true);
  const namespaces = new Set();
  function reject(node) {
    const pos = file.getLineAndCharacterOfPosition(node.getStart(file));
    throw new Error(`bundle.js:${pos.line + 1}:${pos.character + 1} 无法排除原生 Canvas。请检查依赖和转导出，改用命名导入或放入 .client 模块`);
  }
  for (const node of file.statements) {
    if (node.moduleSpecifier?.text !== "nsh") continue;
    const clause = node.importClause;
    if (clause?.name) reject(clause);
    const bindings = clause?.namedBindings ?? node.exportClause;
    if (!bindings) {
      if (ts.isExportDeclaration(node)) reject(node);
    } else if (ts.isNamespaceImport(bindings)) {
      namespaces.add(bindings);
    } else if (!bindings.elements || bindings.elements.some(s => (s.propertyName ?? s.name).text === "Canvas")) {
      reject(bindings);
    }
  }
  const binding = namespaces.size && resolveBinding(file);
  function visit(node) {
    if (binding && ts.isIdentifier(node) && namespaces.has(binding(node))
      && !ts.isNamespaceImport(node.parent)) {
      const key = member(node.parent);
      if (node.parent.expression !== node || !key || key === "Canvas") reject(node);
    }
    if (ts.isCallExpression(node) && node.arguments[0]?.text === "nsh" &&
      (node.expression.kind === ts.SyntaxKind.ImportKeyword || node.expression.text === "require")) reject(node);
    ts.forEachChild(node, visit);
  }
  visit(file);
}

export function transform(name, source, server) {
  const off = server ? "client" : "server";
  if (name.match(/\.(client|server)\.[cm]?[jt]sx?$/)?.[1] === off) return "export {};\n";
  if (!source.includes("nsh")) return source;
  const file = ts.createSourceFile(name, source, ts.ScriptTarget.Latest, true);
  const tags = new Map();
  const namespaces = new Map();
  const edits = [];
  const edit = (start, end, code = "") => edits.push({ start, end, code });
  for (const node of file.statements) {
    const imported = ts.isImportDeclaration(node);
    if (!imported && !ts.isExportDeclaration(node)) continue;
    const from = node.moduleSpecifier?.text;
    if (server && from === "nsh/web") {
      edit(node.moduleSpecifier.getStart(file), node.moduleSpecifier.end, '"kxed/nsh-head"');
      continue;
    }
    if (from !== MODULE && !(server && from === "nsh")) continue;
    const bindings = imported ? node.importClause?.namedBindings : node.exportClause;
    if (!bindings || node.importClause?.isTypeOnly || node.isTypeOnly) continue;
    if (ts.isNamespaceImport(bindings)) {
      namespaces.set(bindings, from);
      continue;
    }
    if (!ts.isNamedImports(bindings) && !ts.isNamedExports(bindings)) continue;
    const keep = [];
    const canvas = [];
    for (const specifier of bindings.elements) {
      const original = (specifier.propertyName ?? specifier.name).text;
      if (imported && (from === MODULE || original === "Canvas")) tags.set(specifier, original);
      if (from === "nsh" && original === "Canvas" && !specifier.isTypeOnly) {
        canvas.push(specifier.getText(file));
      } else {
        keep.push(specifier.getText(file));
      }
    }
    if (canvas.length) {
      edit(bindings.getStart(file), bindings.end, "{ " + keep.join(", ") + " }");
      const op = imported ? "import" : "export";
      edit(node.end, node.end, '\n' + op + ' { ' + canvas.join(", ") + ' } from "kxed/nsh";');
    }
  }

  const binding = (tags.size || namespaces.size) && resolveBinding(file);
  let nativeAlias;
  function canvasAlias() {
    if (!nativeAlias) {
      nativeAlias = "__kxCanvas";
      while (source.includes(nativeAlias)) nativeAlias += "_";
      const at = file.statements.at(-1).end;
      edit(at, at, '\nimport { Canvas as ' + nativeAlias + ' } from "kxed/nsh";');
    }
    return nativeAlias;
  }
  function property(element) {
    const key = element.propertyName ?? element.name;
    if (ts.isComputedPropertyName(key)) {
      return ts.isStringLiteralLike(key.expression) ? key.expression.text : undefined;
    }
    return key.text;
  }
  function component(node, seen = new Set()) {
    if (ts.isIdentifier(node)) {
      const declaration = binding(node);
      if (!declaration || seen.has(declaration)) return;
      seen.add(declaration);
      if (ts.isVariableDeclaration(declaration) && declaration.initializer &&
        declaration.parent.flags & ts.NodeFlags.Const) {
        return component(declaration.initializer, seen);
      }
      if (ts.isBindingElement(declaration) && ts.isObjectBindingPattern(declaration.parent)) {
        const parent = declaration.parent.parent;
        if (ts.isVariableDeclaration(parent) && parent.initializer &&
            namespaces.has(binding(parent.initializer))) {
          return property(declaration);
        }
      }
      return tags.get(declaration);
    }
    if (!(ts.isPropertyAccessExpression(node) || ts.isElementAccessExpression(node))
      || !namespaces.has(binding(node.expression))) return;
    return member(node);
  }
  function visit(node) {
    if (server && (ts.isPropertyAccessExpression(node) || ts.isElementAccessExpression(node))
      && namespaces.get(binding(node.expression)) === "nsh" && component(node) === "Canvas") {
      edit(node.getStart(file), node.end, canvasAlias());
      return;
    }
    if (server && ts.isVariableDeclaration(node) && node.initializer && ts.isObjectBindingPattern(node.name)
      && namespaces.get(binding(node.initializer)) === "nsh") {
      const fields = node.name.elements.map(element => {
        const key = property(element);
        if (element.dotDotDotToken || key == null) {
          throw new Error(name + " 中的动态 nsh 解构无法保证 Canvas 仅在客户端执行，请改用命名导入");
        }
        const quoted = JSON.stringify(key);
        const value = key === "Canvas" ? canvasAlias() : node.initializer.getText(file) + "[" + quoted + "]";
        return quoted + ": " + value;
      });
      edit(node.initializer.getStart(file), node.initializer.end, "{ " + fields.join(", ") + " }");
      visit(node.name);
      return;
    }
    if (ts.isJsxElement(node) || ts.isJsxSelfClosingElement(node)) {
      const tag = ts.isJsxElement(node) ? node.openingElement : node;
      const type = component(tag.tagName);
      const canvas = server && type === "Canvas";
      if (canvas || type === "ClientOnly" || type === "ServerOnly") {
        const skip = canvas || server === (type === "ClientOnly");
        visit(tag.tagName);
        for (const prop of tag.attributes.properties) {
          if (ts.isJsxAttribute(prop) && ((!server && prop.name.text === "fallback") ||
            (canvas && prop.name.text === "draw") ||
            (skip && prop.name.text === "children"))) {
            edit(prop.getStart(file), prop.end);
          } else {
            visit(prop);
          }
        }
        if (ts.isJsxElement(node)) {
          if (skip) edit(tag.end, node.closingElement.getStart(file));
          else node.children.forEach(visit);
          visit(node.closingElement.tagName);
        }
        return;
      }
    }
    ts.forEachChild(node, visit);
  }
  if (binding) visit(file);
  for (const { start, end, code } of edits.sort((a, b) => b.start - a.start)) {
    source = source.slice(0, start) + code + source.slice(end);
  }
  return source;
}
