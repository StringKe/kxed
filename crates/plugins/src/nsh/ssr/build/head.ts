import { cleanup, effect, host, untracked } from "nsh";
import type { HeadMeta, HeadProps } from "nsh/web";

const active = new Set<HeadProps>();

function publish() {
  const current: HeadProps = {};
  const meta = new Map<string, HeadMeta[]>();
  for (const entry of active) {
    if (entry.title != null) current.title = entry.title;
    if (entry.description != null) current.description = entry.description;
    if (entry.canonical != null) current.canonical = entry.canonical;
    if (entry.lang != null) current.lang = entry.lang;
    if (entry.jsonLd != null) current.jsonLd = entry.jsonLd;
    const own = new Map<string, HeadMeta[]>();
    for (const item of entry.meta ?? []) {
      if (item?.content == null) continue;
      const key = item.property ? "property:" + item.property : "name:" + item.name;
      const list = own.get(key) ?? [];
      list.push(item);
      own.set(key, list);
    }
    for (const [name, values] of own) meta.set(name, values);
  }
  current.meta = Array.from(meta.values()).flat();
  host.post("kx:head", current);
}

export function Head(props: HeadProps) {
  const entry: HeadProps = {};
  active.add(entry);
  effect(() => {
    entry.title = props.title;
    entry.description = props.description;
    entry.canonical = props.canonical;
    entry.lang = props.lang;
    entry.meta = props.meta;
    entry.jsonLd = props.jsonLd;
    untracked(publish);
  });
  cleanup(() => {
    active.delete(entry);
    untracked(publish);
  });
  return null;
}
