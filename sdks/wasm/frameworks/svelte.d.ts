import type { Component, ComponentProps } from 'svelte';
import type { Renderer, HtmlOptions, RenderResult } from "../index.js";
export function renderPdf<C extends Component<any>>(renderer: Renderer, component: C, props: ComponentProps<C>, options?: HtmlOptions): Promise<RenderResult>;
