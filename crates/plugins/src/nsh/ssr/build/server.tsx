import { View, type CanvasProps } from "nsh";
import type { BoundaryProps } from "kxed/nsh";
import { boundaryKey } from "./shared";

export function ServerOnly(props: BoundaryProps) {
  const key = boundaryKey("server", props.id);
  return <View testID={key} style={props.style}>{props.children}</View>;
}

export function ClientOnly(props: BoundaryProps & { fallback?: BoundaryProps["children"] }) {
  const key = boundaryKey("client", props.id);
  return <View testID={key} style={props.style}>{props.fallback}</View>;
}

export function Canvas(props: CanvasProps) {
  return <View testID={props.testID} style={props.style} accessibilityLabel={props.accessibilityLabel} />;
}
