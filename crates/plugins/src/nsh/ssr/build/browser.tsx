import { host, signal, View } from "nsh";
import type { BoundaryProps } from "kxed/nsh";
import { boundaryKey } from "./shared";

export { Canvas } from "nsh";

export function ClientOnly(props: BoundaryProps) {
  const key = boundaryKey("client", props.id);
  return <View testID={key} style={props.style}>{props.children}</View>;
}

export function ServerOnly(props: BoundaryProps) {
  const id = props.id;
  const key = boundaryKey("server", id);
  const measured = signal<number | undefined>(undefined);
  host.on<{ id: string; height: number }>("kx:measure", ({ id: target, height }) => {
    if (target === id && Number.isFinite(height) && height >= 0) measured.set(Math.ceil(height));
  });
  return <View testID={key} style={[{ height: measured() }, props.style]} />;
}
