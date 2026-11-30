import type { RenderResult } from "./index.js";

export function mountPreview<Input>(
  container: HTMLElement,
  render: (input: Input) => Promise<RenderResult>,
  options?: {
    onResult?(result:
      | { revision: number; diagnostics: RenderResult["diagnostics"] }
      | { revision: number; error: unknown }): void;
  },
): { update(input: Input): Promise<void>; dispose(): void };
