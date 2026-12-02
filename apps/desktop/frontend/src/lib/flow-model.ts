// Flows: the canvas model behind the Flows page, kept apart from the canvas so it can be tested on its own.
//
// A flow is a saved pipeline (blocks and the wires between them) plus its settings (on or off, what starts it,
// where the blocks sit). The canvas has one Start block (the flow's input), tool blocks, and logic blocks (If, Wait,
// Merge, Save to folder), which the engine knows by reserved tool ids. Wires go from an output dot to an input dot.

import type { Pipeline, PipelineInputSource, PipelineLinkNode, PipelineNode, ToolSummary } from './contracts';

export const START = 'start';
export const LOGIC = {
  if: 'flow.if', wait: 'flow.wait', merge: 'flow.merge',
  save: 'flow.save', move: 'flow.move', rename: 'flow.rename', append: 'flow.append', notify: 'flow.notify', open: 'flow.open',
} as const;
/** The palette's two groups of built-in blocks. */
export const LOGIC_BLOCKS = [LOGIC.if, LOGIC.wait, LOGIC.merge] as const;
export const OUTPUT_BLOCKS = [LOGIC.save, LOGIC.move, LOGIC.rename, LOGIC.append, LOGIC.notify, LOGIC.open] as const;
export type LogicId = (typeof LOGIC)[keyof typeof LOGIC];
export const LOGIC_IDS: readonly string[] = Object.values(LOGIC);

export type Every =
  | { unit: 'minutes'; n: number }
  | { unit: 'hours'; n: number }
  | { unit: 'day'; at: string }
  | { unit: 'week'; day: number; at: string };

export type Trigger =
  | { kind: 'manual' }
  | { kind: 'folder'; path: string; pattern: string }
  | { kind: 'schedule'; every: Every }
  | { kind: 'clipboard'; contains: string }
  | { kind: 'startup' }
  /** Another Arcade app announced `event` (Link app.event), such as Lens capturing text. */
  | { kind: 'app_event'; app: string; event: string; title: string };

export interface FlowRun { at: number; ok: boolean; message: string; trigger: string }

export interface FlowLayout { input: string; positions: Record<string, { x: number; y: number }> }

export interface FlowSettings { enabled: boolean; trigger: Trigger; layout: FlowLayout | null; runs: FlowRun[] }

export interface FlowEntry { pipeline: Pipeline; settings: FlowSettings }

export interface BlockData extends Record<string, unknown> {
  toolId: string;
  link?: PipelineLinkNode;
  options: Record<string, unknown>;
}

export interface CanvasNode { id: string; type: 'start' | 'tool' | 'logic'; position: { x: number; y: number }; data: BlockData }

export interface CanvasEdge { id: string; source: string; target: string; sourceHandle: string; targetHandle: string }

export const DAYS = ['Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday', 'Sunday'];

export function logicIcon(id: string): 'code' | 'clock' | 'layout' | 'folder' | 'arrowRight' | 'edit' | 'list' | 'info' | 'external' | 'sparkle' {
  switch (id) {
    case LOGIC.if: return 'code';
    case LOGIC.wait: return 'clock';
    case LOGIC.merge: return 'layout';
    case LOGIC.save: return 'folder';
    case LOGIC.move: return 'arrowRight';
    case LOGIC.rename: return 'edit';
    case LOGIC.append: return 'list';
    case LOGIC.notify: return 'info';
    case LOGIC.open: return 'external';
    default: return 'sparkle';
  }
}

export function logicName(id: string): string {
  switch (id) {
    case LOGIC.if: return 'If';
    case LOGIC.wait: return 'Wait';
    case LOGIC.merge: return 'Merge';
    case LOGIC.save: return 'Save to folder';
    case LOGIC.move: return 'Move to folder';
    case LOGIC.rename: return 'Rename';
    case LOGIC.append: return 'Add to a file';
    case LOGIC.notify: return 'Notify';
    case LOGIC.open: return 'Open';
    default: return id;
  }
}

export function isLogic(id: string): boolean {
  return LOGIC_IDS.includes(id);
}

/** How many output dots a block has. */
export function outputCount(node: CanvasNode): number {
  return node.type === 'logic' && node.data.toolId === LOGIC.if ? 2 : 1;
}

/** Merge takes any number of wires; every other block one. */
export function takesManyInputs(node: CanvasNode): boolean {
  return node.type === 'logic' && node.data.toolId === LOGIC.merge;
}

export function edgeId(source: string, sourceHandle: string, target: string): string {
  return `${source}:${sourceHandle}->${target}`;
}

export function outputIndex(handle: string | null | undefined): number {
  const index = Number((handle ?? 'out-0').replace(/^out-/, ''));
  return Number.isInteger(index) && index >= 0 ? index : 0;
}

/** What a trigger hands the flow: a folder flow a file, a clipboard flow text, the others nothing. */
export function triggerInput(trigger: Trigger): 'file' | 'text' | 'none' | 'any' {
  switch (trigger.kind) {
    case 'folder': return 'file';
    case 'clipboard': return 'text';
    case 'schedule':
    case 'startup': return 'none';
    default: return 'any';
  }
}

export function describeTrigger(trigger: Trigger): string {
  switch (trigger.kind) {
    case 'manual': return 'Runs when you start it';
    case 'folder': return `New ${trigger.pattern.trim() ? `${trigger.pattern.trim()} ` : ''}file in ${folderName(trigger.path)}`;
    case 'clipboard': return trigger.contains.trim() ? `Copied text containing “${trigger.contains.trim()}”` : 'Copied text';
    case 'startup': return 'When Box starts';
    case 'app_event': return trigger.title ? `When ${trigger.title.charAt(0).toLowerCase()}${trigger.title.slice(1)}` : `When ${trigger.app.replace(/^arcade\./, '')} sends ${trigger.event}`;
    case 'schedule': {
      const every = trigger.every;
      if (every.unit === 'minutes') return every.n === 1 ? 'Every minute' : `Every ${every.n} minutes`;
      if (every.unit === 'hours') return every.n === 1 ? 'Every hour' : `Every ${every.n} hours`;
      if (every.unit === 'day') return `Every day at ${every.at}`;
      return `Every ${DAYS[every.day] ?? 'week'} at ${every.at}`;
    }
  }
}

function folderName(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] || path || 'a folder';
}

function normalizeType(value: string): string {
  return value.replace(/\[\]$/, '');
}

/** Whether a tool accepts a value of `type` (the same rules as the engine's connection check). */
export function accepts(tool: Pick<ToolSummary, 'inputs'> | undefined, type: string): boolean {
  if (!tool || !type) return false;
  if (type === '*') return tool.inputs.length > 0;
  return tool.inputs.some((accepted) => {
    const normalized = normalizeType(accepted);
    const wanted = normalizeType(type);
    return normalized === wanted
      || (normalized.endsWith('/*') && wanted.startsWith(normalized.slice(0, -1)))
      || (normalized === 'file/any' && wanted.startsWith('file/'))
      || (normalized === 'file/media' && (wanted === 'file/video' || wanted === 'file/audio'))
      || ((normalized === 'network/url' || normalized === 'text/url') && (wanted === 'network/url' || wanted === 'text/url'));
  });
}

/**
 * The types that can come out of `nodeId`'s output: the input type for Start, a tool's outputs, and for a logic
 * block whatever feeds it. `'*'` means anything (an unconnected logic block, or a Start block that takes any input).
 */
export function outputTypes(nodeId: string, nodes: CanvasNode[], edges: CanvasEdge[], tools: ToolSummary[], inputType: string, seen = new Set<string>()): string[] {
  if (seen.has(nodeId)) return [];
  seen.add(nodeId);
  const node = nodes.find((item) => item.id === nodeId);
  if (!node) return [];
  if (node.type === 'start') return inputType && inputType !== 'none' ? [inputType] : [];
  if (node.type === 'tool') return tools.find((tool) => tool.id === node.data.toolId)?.outputs ?? [];
  const sources = edges.filter((edge) => edge.target === nodeId);
  if (!sources.length) return ['*'];
  return [...new Set(sources.flatMap((edge) => outputTypes(edge.source, nodes, edges, tools, inputType, new Set(seen))))];
}

/** Why a wire from `source` to `target` can't be drawn, or '' when it can. */
export function connectionProblem(source: string, sourceHandle: string, target: string, nodes: CanvasNode[], edges: CanvasEdge[], tools: ToolSummary[], inputType: string): string {
  if (source === target) return 'A block cannot feed itself.';
  const to = nodes.find((node) => node.id === target);
  if (!to || to.type === 'start') return 'Nothing goes into Start.';
  if (source === START && inputType === 'none') return 'This flow starts without an input.';
  if (!takesManyInputs(to) && edges.some((edge) => edge.target === target)) return 'This block already has an input. Use Merge to join two wires.';
  if (edges.some((edge) => edge.source === source && edge.sourceHandle === sourceHandle && edge.target === target)) return 'These blocks are already connected.';
  if (reaches(target, source, edges)) return 'That would make a loop.';
  if (to.type === 'tool') {
    const tool = tools.find((item) => item.id === to.data.toolId);
    const types = outputTypes(source, nodes, edges, tools, inputType);
    if (types.includes('*')) return '';
    if (!types.some((type) => accepts(tool, type))) return `${tool?.name ?? 'This tool'} can't take ${types.length ? types.join(' or ') : 'that'}.`;
  }
  return '';
}

function reaches(from: string, to: string, edges: CanvasEdge[]): boolean {
  const stack = [from];
  const seen = new Set<string>();
  while (stack.length) {
    const id = stack.pop()!;
    if (id === to) return true;
    if (seen.has(id)) continue;
    seen.add(id);
    for (const edge of edges) if (edge.source === id) stack.push(edge.target);
  }
  return false;
}

/** The pipeline the canvas describes. Inputs of a Merge keep top-to-bottom order. */
export function toPipeline(id: string, name: string, version: number, nodes: CanvasNode[], edges: CanvasEdge[]): Pipeline {
  const blocks = nodes.filter((node) => node.type !== 'start');
  const y = (nodeId: string) => nodes.find((node) => node.id === nodeId)?.position.y ?? 0;
  const pipelineNodes: PipelineNode[] = blocks.map((node) => {
    const inputs: PipelineInputSource[] = edges
      .filter((edge) => edge.target === node.id)
      .sort((left, right) => y(left.source) - y(right.source))
      .map((edge) => edge.source === START
        ? { kind: 'external', index: 0 }
        : { kind: 'node', nodeId: edge.source, outputIndex: outputIndex(edge.sourceHandle) });
    return {
      id: node.id,
      ...(node.data.link ? { link: node.data.link } : { toolId: node.data.toolId }),
      inputs,
      options: node.data.options,
    };
  });
  const outputNodes = blocks.filter((node) => !edges.some((edge) => edge.source === node.id)).map((node) => node.id);
  return { id, name, version, nodes: pipelineNodes, outputNodes };
}

/** The canvas for a saved pipeline, laid out from its saved positions or, for one made elsewhere, left to right. */
export function fromPipeline(pipeline: Pipeline, layout: FlowLayout | null, keyOf: (node: PipelineNode) => string): { nodes: CanvasNode[]; edges: CanvasEdge[] } {
  const depth = new Map<string, number>();
  const depthOf = (node: PipelineNode, trail: Set<string>): number => {
    if (depth.has(node.id)) return depth.get(node.id)!;
    if (trail.has(node.id)) return 1;
    trail.add(node.id);
    let value = 1;
    for (const input of node.inputs) {
      if (input.kind !== 'node') continue;
      const source = pipeline.nodes.find((item) => item.id === input.nodeId);
      if (source) value = Math.max(value, depthOf(source, trail) + 1);
    }
    depth.set(node.id, value);
    return value;
  };
  const rows = new Map<number, number>();
  const nodes: CanvasNode[] = [{ id: START, type: 'start', position: layout?.positions[START] ?? { x: 0, y: 80 }, data: { toolId: START, options: {} } }];
  for (const node of pipeline.nodes) {
    const column = depthOf(node, new Set());
    const row = rows.get(column) ?? 0;
    rows.set(column, row + 1);
    const toolId = keyOf(node);
    nodes.push({
      id: node.id,
      type: !node.link && isLogic(toolId) ? 'logic' : 'tool',
      position: layout?.positions[node.id] ?? { x: column * 260, y: 80 + row * 150 },
      data: { toolId, ...(node.link ? { link: node.link } : {}), options: { ...(node.options ?? {}) } },
    });
  }
  const edges: CanvasEdge[] = [];
  for (const node of pipeline.nodes) {
    for (const input of node.inputs) {
      const source = input.kind === 'external' ? START : input.nodeId;
      const handle = `out-${input.kind === 'external' ? 0 : input.outputIndex}`;
      edges.push({ id: edgeId(source, handle, node.id), source, target: node.id, sourceHandle: handle, targetHandle: 'in' });
    }
  }
  return { nodes, edges };
}

export function layoutOf(nodes: CanvasNode[], input: string): FlowLayout {
  return { input, positions: Object.fromEntries(nodes.map((node) => [node.id, { x: Math.round(node.position.x), y: Math.round(node.position.y) }])) };
}

/** A block id not yet used: `resize`, `resize-2`… */
export function freshId(base: string, nodes: CanvasNode[]): string {
  const stem = base.toLowerCase().replace(/^arcade\./, '').replace(/^flow\./, '').replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '') || 'block';
  let id = stem;
  for (let n = 2; nodes.some((node) => node.id === id) || id === START; n += 1) id = `${stem}-${n}`;
  return id;
}

/** What still stops the flow from being saved, in the order to fix it. */
export function flowProblems(nodes: CanvasNode[], edges: CanvasEdge[], tools: ToolSummary[], inputType: string, optionsProblem: (node: CanvasNode) => string): string[] {
  const problems: string[] = [];
  const blocks = nodes.filter((node) => node.type !== 'start');
  if (!blocks.length) problems.push('Add a block from the left.');
  if (inputType !== 'none' && blocks.length && !edges.some((edge) => edge.source === START)) problems.push('Connect Start to the first block.');
  for (const node of blocks) {
    const name = node.type === 'logic' ? logicName(node.data.toolId) : tools.find((tool) => tool.id === node.data.toolId)?.name ?? node.data.toolId;
    const tool = node.type === 'tool' ? tools.find((item) => item.id === node.data.toolId) : undefined;
    if (node.type === 'tool' && !tool) { problems.push(`${name} is no longer installed.`); continue; }
    const needsInput = node.type === 'logic' || (tool?.inputs.length ?? 0) > 0;
    if (needsInput && !edges.some((edge) => edge.target === node.id)) problems.push(`${name} needs a wire into it.`);
    if (node.data.toolId === LOGIC.if) {
      const test = node.data.options.test as { field?: string; op?: string; value?: string } | undefined;
      if (!test?.field || !test.op) problems.push('Choose what the If block checks.');
    }
    if ((node.data.toolId === LOGIC.save || node.data.toolId === LOGIC.move) && !isAbsolute(node.data.options.folder)) problems.push(`Choose the folder ${name} puts files in.`);
    if (node.data.toolId === LOGIC.append && !isAbsolute(node.data.options.file)) problems.push('Choose the file Add to a file writes to.');
    const problem = optionsProblem(node);
    if (problem) problems.push(`${name}: ${problem}`);
  }
  return problems;
}

function isAbsolute(path: unknown): boolean {
  return /^([a-zA-Z]:[\\/]|\/|\\\\)/.test(String(path ?? ''));
}

/** Built-in blocks that keep or show a flow's result (so a flow that runs by itself isn't wasted). */
export function keepsResult(toolId: string): boolean {
  return (OUTPUT_BLOCKS as readonly string[]).includes(toolId);
}

export interface Template {
  id: string;
  name: string;
  description: string;
  trigger: Trigger;
  input: string;
  /** Blocks left to right; `from` names the block feeding it (Start when left out), with `out` for an If's No side. */
  blocks: { id: string; toolId: string; options?: Record<string, unknown>; from?: string; out?: number }[];
}

/** Ready-made flows; the page offers those whose tools are installed. Folders are chosen after picking one. */
export const TEMPLATES: Template[] = [
  {
    id: 'shrink-photos', name: 'Shrink new photos', description: 'A photo lands in a folder: resize it to 1920 px and save a copy.',
    trigger: { kind: 'folder', path: '', pattern: '*.jpg' }, input: 'file/image',
    blocks: [
      { id: 'resize', toolId: 'arcade.image.resize', options: { mode: 'longest', edge: 1920 } },
      { id: 'save', toolId: LOGIC.save, options: { folder: '' }, from: 'resize' },
    ],
  },
  {
    id: 'compress-big-pdfs', name: 'Compress big PDFs', description: 'A PDF over 5 MB lands in a folder: compress it and save it.',
    trigger: { kind: 'folder', path: '', pattern: '*.pdf' }, input: 'file/pdf',
    blocks: [
      { id: 'big', toolId: LOGIC.if, options: { test: { field: 'size', op: 'greater', value: '5 MB' } } },
      { id: 'compress', toolId: 'arcade.pdf.compress', from: 'big' },
      { id: 'save', toolId: LOGIC.save, options: { folder: '' }, from: 'compress' },
    ],
  },
  {
    id: 'read-screenshots', name: 'Read text from screenshots', description: 'A screenshot lands in a folder: read its text and save it beside a copy.',
    trigger: { kind: 'folder', path: '', pattern: '*.png' }, input: 'file/image',
    blocks: [
      { id: 'ocr', toolId: 'arcade.image.ocr' },
      { id: 'save', toolId: LOGIC.save, options: { folder: '' }, from: 'ocr' },
    ],
  },
  {
    id: 'clean-copied-text', name: 'Tidy copied text', description: 'Copied text: clean up spaces and line breaks, then keep it in a folder.',
    trigger: { kind: 'clipboard', contains: '' }, input: 'text/plain',
    blocks: [
      { id: 'clean', toolId: 'arcade.text.clean' },
      { id: 'save', toolId: LOGIC.save, options: { folder: '' }, from: 'clean' },
    ],
  },
  {
    id: 'file-screenshots', name: 'File screenshots by date', description: 'A screenshot lands in a folder: put the date in its name and move it to an archive folder.',
    trigger: { kind: 'folder', path: '', pattern: '*.png' }, input: 'file/image',
    blocks: [
      { id: 'rename', toolId: LOGIC.rename, options: { pattern: '{date} {name}' } },
      { id: 'move', toolId: LOGIC.move, options: { folder: '' }, from: 'rename' },
    ],
  },
  {
    id: 'log-copied-links', name: 'Keep a list of copied links', description: 'Copy text with a link in it: add the link to a list file and tell you.',
    trigger: { kind: 'clipboard', contains: 'http' }, input: 'text/plain',
    blocks: [
      { id: 'links', toolId: 'arcade.text.extract', options: { what: 'links', unique: true } },
      { id: 'list', toolId: LOGIC.append, options: { file: '', line: '{date} {time},{text}' }, from: 'links' },
      { id: 'tell', toolId: LOGIC.notify, options: { title: 'Link saved', message: '{text}' }, from: 'list' },
    ],
  },
  {
    id: 'videos-to-mp4', name: 'Make videos smaller', description: 'A video lands in a folder: compress it and save it.',
    trigger: { kind: 'folder', path: '', pattern: '' }, input: 'file/video',
    blocks: [
      { id: 'compress', toolId: 'arcade.video.compress' },
      { id: 'save', toolId: LOGIC.save, options: { folder: '' }, from: 'compress' },
    ],
  },
];

export function templateAvailable(template: Template, tools: ToolSummary[]): boolean {
  return template.blocks.every((block) => isLogic(block.toolId) || tools.some((tool) => tool.id === block.toolId));
}

export function fromTemplate(template: Template): { nodes: CanvasNode[]; edges: CanvasEdge[] } {
  const nodes: CanvasNode[] = [{ id: START, type: 'start', position: { x: 0, y: 80 }, data: { toolId: START, options: {} } }];
  const edges: CanvasEdge[] = [];
  template.blocks.forEach((block, index) => {
    nodes.push({
      id: block.id,
      type: isLogic(block.toolId) ? 'logic' : 'tool',
      position: { x: (index + 1) * 260, y: 80 },
      data: { toolId: block.toolId, options: structuredClone(block.options ?? {}) },
    });
    const source = block.from ?? START;
    const handle = `out-${block.out ?? 0}`;
    edges.push({ id: edgeId(source, handle, block.id), source, target: block.id, sourceHandle: handle, targetHandle: 'in' });
  });
  return { nodes, edges };
}

export function timeAgo(seconds: number, now = Date.now() / 1000): string {
  const elapsed = Math.max(0, now - seconds);
  if (elapsed < 60) return 'just now';
  if (elapsed < 3600) return `${Math.floor(elapsed / 60)} min ago`;
  if (elapsed < 86400) return `${Math.floor(elapsed / 3600)} h ago`;
  return new Date(seconds * 1000).toLocaleDateString();
}
