declare module "kxed/nsh" {
  import type { JSX, ViewProps } from "nsh";

  export interface BoundaryProps {
    /** 在同一页面中保持唯一。 */
    id: string;
    style?: ViewProps["style"];
    children?: JSX.Element;
  }

  export function ClientOnly(props: BoundaryProps & { fallback?: JSX.Element }): JSX.Element;
  export function ServerOnly(props: BoundaryProps): JSX.Element;
  export { Canvas } from "nsh";
}
