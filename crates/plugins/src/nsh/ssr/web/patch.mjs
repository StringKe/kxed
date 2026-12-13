import { readFileSync } from 'node:fs'

const hydration = readFileSync(new URL('./hydrate.js', import.meta.url), 'utf8')

export function patchPlayer(source) {
  function replace(original, updated, occurrences = 1) {
    const parts = source.split(original)
    if (parts.length !== occurrences + 1) {
      throw new Error(`nsh Web 0.9.0 运行时与水合补丁不匹配，检查 ${original.trim().split('\n')[0]}`)
    }
    source = parts.join(updated)
  }

  replace('class Player {', hydration + '\nclass Player {')
  replace('this.root = document.createElement("div");',
    'this.root = kxRoot(container);')
  replace('container.append(this.root);', 'if (!this.root.parentNode) container.append(this.root);')
  replace('root.textContent = "";', `this.kxPending = this.app === 1 && root.dataset?.nshSsr != null;
    if (this.kxPending) this.kxStatic = kxServerContent(root);
    else {
      root.textContent = "";
      if (root.dataset) {
        delete root.dataset.nshHydrated;
        delete root.dataset.nshSsr;
      }
    }`)
  replace('if (this.starting && !this.root.classList.contains("nsh-hidden"))',
    'if (this.starting && !this.kxPending && !this.kxReady && !this.root.classList.contains("nsh-hidden"))')
  replace('this.stopping = true;', `this.stopping = true;
    this.kxSizes?.disconnect();
    this.kxStatic = this.kxSizes = this.kxAdopt = null;
    this.kxPending = this.kxReady = false;`)
  replace('this.started = true;', 'this.started = true;\n    kxSignalHydration(this);')
  replace('this.measureBatchBaselines(batch);', `this.measureBatchBaselines(batch);
    if (this.kxPending && batch.some(item => item[0] === "i" && item[1] === ROOT_ID)) {
      this.kxAdopt = new KxAdoption(this.root, batch);
    }`)
  replace('if (this.autoFocusing?.size) this.focusAppeared();', `if (this.kxAdopt?.active) this.autoFocusing?.clear();
    if (this.autoFocusing?.size) this.focusAppeared();
    if (this.kxAdopt) this.kxAdopt.finish(this);`)

  replace('    root.addEventListener("click", (e) => {',
    '    root.addEventListener("click", (e) => {\n      if (kxStaticTarget(this, e)) return;')
  for (const handler of ['pointerDown', 'mouseDown', 'keyDown', 'contextMenu', 'copyText']) {
    replace(`(e) => this.${handler}(e));`, `(e) => !kxStaticTarget(this, e) && this.${handler}(e));`)
  }
  replace('  op_c([, id, kind]) {\n    let el;',
    '  op_c([, id, kind]) {\n    let el = this.kxAdopt?.take(id);')
  replace('      el = document.createElement("div");', '      el ??= document.createElement("div");', 4)
  replace('      const img = document.createElement("img");\n      img.draggable = false;',
    `      const img = (this.kxAdopt && el.querySelector(":scope > img")) ?? document.createElement("img");
      img.removeAttribute("style");
      img.draggable = false;`)
  replace('      el.append(img);\n      el._img = img;',
    '      if (!img.parentNode) el.append(img);\n      el._img = img;')
  replace('    this.placeChild(host, child, before && before.parentNode === host ? before : last);',
    `    if (parent._kxFallback) {
      parent._kxFallback.remove();
      parent._kxFallback = null;
    }
    if (!this.kxAdopt || child.parentNode !== host || parent._kind === "stack") {
      this.placeChild(host, child, before && before.parentNode === host ? before : last);
    }`)
  replace('    this.views.delete(id);',
    '    if (el._kxContent?.parentElement === el) this.kxSizes?.unobserve(el._kxContent);\n    this.views.delete(id);')
  replace('    else delete el.dataset.testid;',
    '    else delete el.dataset.testid;\n    if (this.kxStatic) kxWatchContent(this, el, props.testID);')
  replace('    const tag = config.multiline ? "TEXTAREA" : "INPUT";',
    `    const tag = config.multiline ? "TEXTAREA" : "INPUT";
    if (!field && this.kxAdopt) field = this.kxAdopt.field(this, el, tag);`)
  replace('    if (count < field._count) {',
    '    if (this.kxAdopt?.edits.has(el) || count < field._count) {')
  return source
}
