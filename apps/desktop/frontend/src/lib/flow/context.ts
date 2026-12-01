// What the canvas blocks need from the page, passed through Svelte context so the blocks stay small.
import { getContext, setContext } from 'svelte';
import type { ToolSummary } from '../contracts';

export interface FlowCanvasContext {
  tools: () => ToolSummary[];
  /** A short line under a block's name: its settings, or for Start the trigger. */
  detail: (id: string) => string;
  /** After a test run: how the block did. */
  status: (id: string) => '' | 'ok' | 'failed' | 'skipped';
  /** Whether Start hands the flow an input (so it gets an output dot). */
  hasInput: () => boolean;
}

const KEY = Symbol('flow-canvas');

export function provideFlowCanvas(context: FlowCanvasContext): void {
  setContext(KEY, context);
}

export function flowCanvas(): FlowCanvasContext {
  return getContext<FlowCanvasContext>(KEY);
}
