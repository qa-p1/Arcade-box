<script lang="ts">
  // Flows: the list of saved flows (each with its switch and last runs) and the canvas editor. Blocks are dragged
  // around the canvas and joined by drawing a wire from a dot on the right of one block to the dot on the left of
  // the next. The Start block holds what starts the flow; the panel on the right edits the selected block.
  import { onMount } from 'svelte';
  import { SvelteFlow, Background, Controls, type Node, type Edge, type Connection } from '@xyflow/svelte';
  import '@xyflow/svelte/dist/style.css';
  import Icon from './Icon.svelte';
  import ResultActions from './ResultActions.svelte';
  import ActivityList from './ActivityList.svelte';
  import { availableAppEvents, type AppEventChoice } from './arcade';
  import StandardToolForm from './StandardToolForm.svelte';
  import BlockNode from './flow/BlockNode.svelte';
  import { provideFlowCanvas } from './flow/context';
  import type { Pipeline, PipelineNode, SelectedFile, ToolInput, ToolOutput, ToolSummary } from './contracts';
  import {
    cancelResultLinkAction, chooseFlowFile, chooseFlowFolder, copyText, deletePipeline, listFlows, listTools, openArtifact, pipelineLinkActions,
    revealArtifact, runPipeline, savePipeline, selectFiles, setFlowSettings, watchFlowsChanged, watchLinkChanged, type PipelineLinkAction,
  } from './arcade';
  import { fileInputMime, isRunnable, typeLabel } from './tool-utils';
  import { defaultUiValues, serializeStandardUiOptions, standardUiOptionsProblem, type UiValues } from './standard-ui';
  import {
    DAYS, LOGIC, LOGIC_BLOCKS, OUTPUT_BLOCKS, START, TEMPLATES, keepsResult, logicIcon, connectionProblem, describeTrigger, edgeId, flowProblems, freshId, fromPipeline, fromTemplate, layoutOf,
    isLogic, logicName, templateAvailable, timeAgo, toPipeline, triggerInput,
    type BlockData, type CanvasEdge, type CanvasNode, type Every, type FlowEntry, type FlowSettings, type Template, type Trigger,
  } from './flow-model';

  let { tools, onToolsChanged }: { tools: ToolSummary[]; onToolsChanged: (tools: ToolSummary[]) => void } = $props();

  // Installed Arcade apps' actions can be blocks too.
  let linkActions = $state<PipelineLinkAction[]>([]);
  const allTools = $derived([...tools, ...linkActions.map((peer): ToolSummary => ({
    id: `link:${peer.app}:${peer.action}`, name: `${peer.title} · ${peer.name}`,
    description: '', category: 'Connected apps', aliases: [], privacyClass: 'LOCAL', status: 'implemented',
    inputs: peer.accepts, outputs: peer.produces,
    ui: { version: 1, input: { kind: peer.accepts.length ? (peer.accepts.some((t) => t.startsWith('file/')) ? 'file' : 'text') : 'none', label: 'Input' }, controls: [] },
  }))]);
  const blockTools = $derived(allTools.filter((tool) => isRunnable(tool) && tool.ui?.version === 1
    && tool.ui.input.kind !== 'folder' && tool.ui.input.kind !== 'files' && (tool.ui.input.minItems ?? 1) <= 1));
  function peerFor(id: string): PipelineLinkAction | undefined { return linkActions.find((p) => id === `link:${p.app}:${p.action}`); }
  function keyOf(node: PipelineNode): string { return node.link ? `link:${node.link.app}:${node.link.action}` : node.toolId || ''; }

  let flows = $state<FlowEntry[]>([]);
  let loading = $state(true);
  let listError = $state('');
  let busyId = $state('');

  // The editor.
  let editing = $state(false);
  let currentId = $state('');
  let currentVersion = $state(0);
  let flowName = $state('');
  let enabled = $state(false);
  let trigger = $state<Trigger>({ kind: 'manual' });
  let inputType = $state('');
  let nodes = $state.raw<Node<BlockData>[]>([]);
  let edges = $state.raw<Edge[]>([]);
  let selectedId = $state('');
  let paletteQuery = $state('');
  let wireHint = $state('');
  let saving = $state(false);
  let message = $state('');
  let error = $state('');
  let testText = $state('');
  let testFile = $state<SelectedFile | null>(null);
  let running = $state(false);
  let requestId = $state('');
  let runOutputs = $state<{ node: string; outputs: ToolOutput[] }[]>([]);
  let runStatus = $state<Record<string, 'ok' | 'skipped'>>({});
  let runFailed = $state(false);

  const nodeTypes = { start: BlockNode, tool: BlockNode, logic: BlockNode };
  const canvasNodes = $derived(nodes as unknown as CanvasNode[]);
  const canvasEdges = $derived(edges.map((edge): CanvasEdge => ({ id: edge.id, source: edge.source, target: edge.target, sourceHandle: edge.sourceHandle ?? 'out-0', targetHandle: edge.targetHandle ?? 'in' })));
  const selected = $derived(nodes.find((node) => node.id === selectedId));
  const selectedTool = $derived(selected?.type === 'tool' ? allTools.find((tool) => tool.id === selected.data.toolId) : undefined);
  const flowId = $derived(currentId || slugify(flowName));

  const inputChoices = $derived.by(() => {
    const kind = triggerInput(trigger);
    if (kind === 'none') return ['none'];
    if (kind === 'text') return ['text/plain'];
    const types = new Set<string>();
    for (const tool of blockTools) for (const type of tool.inputs) {
      const normalized = type.replace(/\[\]$/, '');
      if (normalized !== 'file/any' && normalized !== 'file/media' && (kind !== 'file' || normalized.startsWith('file/'))) types.add(normalized);
    }
    const list = [...types].sort((a, b) => typeLabel(a).localeCompare(typeLabel(b)));
    return kind === 'file' ? list : ['none', ...list];
  });

  const problems = $derived(editing ? [
    ...(!flowName.trim() ? ['Give the flow a name.'] : []),
    ...(flowName.trim() && !/^[a-z0-9]+(?:-[a-z0-9]+)*$/.test(flowId) ? ['Use a name with letters or numbers.'] : []),
    ...(trigger.kind === 'folder' && !trigger.path ? ['Choose the folder that starts the flow.'] : []),
    ...flowProblems(canvasNodes, canvasEdges, allTools, inputType, optionsProblem),
  ] : []);
  const keepsNothing = $derived(trigger.kind !== 'manual' && !nodes.some((node) => keepsResult(node.data.toolId)));

  const palette = $derived.by(() => {
    const query = paletteQuery.trim().toLowerCase();
    const from = selected ?? nodes.find((node) => node.id === START);
    const fits = (tool: ToolSummary) => {
      if (!from) return true;
      if (from.id === START && inputType === 'none') return tool.inputs.length === 0;
      const candidate: CanvasNode = { id: '__new__', type: 'tool', position: { x: 0, y: 0 }, data: { toolId: tool.id, options: {} } };
      return !connectionProblem(from.id, 'out-0', candidate.id, [...canvasNodes, candidate], canvasEdges, allTools, inputType);
    };
    return blockTools
      .filter((tool) => !query || `${tool.name} ${tool.category} ${tool.aliases.join(' ')}`.toLowerCase().includes(query))
      .map((tool) => ({ tool, fits: fits(tool) }))
      .sort((a, b) => Number(b.fits) - Number(a.fits) || a.tool.name.localeCompare(b.tool.name));
  });
  const templates = $derived(TEMPLATES.filter((template) => templateAvailable(template, allTools)));

  provideFlowCanvas({
    tools: () => allTools,
    detail: (id) => detailOf(id),
    status: (id) => runStatus[id] ?? (runFailed && id === START ? 'failed' : ''),
    hasInput: () => inputType !== 'none',
  });

  onMount(() => {
    void refresh();
    void refreshLinkActions();
    let disposed = false;
    const stops: (() => void)[] = [];
    const keep = (stop: () => void) => { if (disposed) stop(); else stops.push(stop); };
    void watchLinkChanged(() => void refreshLinkActions()).then(keep);
    void watchFlowsChanged(() => { if (!editing) void refresh(); }).then(keep);
    return () => { disposed = true; stops.forEach((stop) => stop()); if (requestId) void cancelResultLinkAction(requestId); };
  });

  async function refreshLinkActions(): Promise<void> { linkActions = await pipelineLinkActions().catch(() => []); }

  async function refresh(): Promise<void> {
    try {
      flows = (await listFlows()).sort((a, b) => (a.pipeline.name || a.pipeline.id).localeCompare(b.pipeline.name || b.pipeline.id));
      listError = '';
    } catch (cause) {
      listError = errorMessage(cause);
    } finally {
      loading = false;
    }
  }

  function errorMessage(cause: unknown): string {
    if (typeof cause === 'string') return cause;
    if (cause instanceof Error) return cause.message;
    return 'Box could not do that.';
  }

  function slugify(value: string): string {
    return value.toLowerCase().trim().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');
  }

  function detailOf(id: string): string {
    if (id === START) return `${describeTrigger(trigger)}${inputType && inputType !== 'none' ? ` · ${typeLabel(inputType)}` : ''}`;
    const node = nodes.find((item) => item.id === id);
    if (!node) return '';
    const options = node.data.options;
    switch (node.data.toolId) {
      case LOGIC.if: {
        const test = options.test as { field?: string; op?: string; value?: string } | undefined;
        return test?.field ? `${FIELDS[test.field] ?? test.field} ${OPS[test.op ?? ''] ?? test.op} ${test.value ?? ''}`.trim() : 'Choose a test';
      }
      case LOGIC.wait: return `${Number(options.seconds ?? 0)} s`;
      case LOGIC.merge: return 'Whichever arrives';
      case LOGIC.save: case LOGIC.move: return String(options.folder || 'Choose a folder');
      case LOGIC.rename: return String(options.pattern || '{name}');
      case LOGIC.append: return String(options.file || 'Choose a file');
      case LOGIC.notify: return String(options.title || 'Arcade Box');
      case LOGIC.open: return 'In its usual app';
      default: {
        const tool = allTools.find((item) => item.id === node.data.toolId);
        if (!tool) return 'Not installed';
        return `${tool.inputs.map(typeLabel).join(', ') || 'No input'} → ${tool.outputs.map(typeLabel).join(', ') || 'Nothing'}`;
      }
    }
  }

  const BLOCK_DEFAULTS: Record<string, Record<string, unknown>> = {
    [LOGIC.if]: { test: { field: 'extension', op: 'is', value: '' } },
    [LOGIC.wait]: { seconds: 10 },
    [LOGIC.save]: { folder: '' },
    [LOGIC.move]: { folder: '', pattern: '' },
    [LOGIC.rename]: { pattern: '{date} {name}' },
    [LOGIC.append]: { file: '', line: '{date} {time},{text}' },
    [LOGIC.notify]: { title: 'Arcade Box', message: '{text}' },
  };
  const FIELDS: Record<string, string> = { name: 'Name', extension: 'Extension', type: 'Type', size: 'Size', text: 'Text' };
  const OPS: Record<string, string> = { is: 'is', is_not: 'is not', contains: 'contains', starts_with: 'starts with', ends_with: 'ends with', greater: 'is over', less: 'is under' };

  function valuesOf(node: Node<BlockData>, tool: ToolSummary | undefined): UiValues {
    const values = defaultUiValues(tool?.ui);
    for (const [key, value] of Object.entries(node.data.options)) {
      values[key] = typeof value === 'boolean' || typeof value === 'number' || typeof value === 'string' ? String(value) : values[key] ?? '';
    }
    return values;
  }

  function optionsProblem(node: CanvasNode): string {
    if (node.type !== 'tool' || node.data.link) return '';
    const tool = allTools.find((item) => item.id === node.data.toolId);
    return tool?.ui ? standardUiOptionsProblem(tool.ui, valuesOf(node as Node<BlockData>, tool)) : '';
  }

  function toolOptions(tool: ToolSummary, values: UiValues): Record<string, unknown> {
    const options = serializeStandardUiOptions(tool.ui, values);
    for (const control of tool.ui?.controls ?? []) if (control.type === 'directory') delete options[control.key];
    return options;
  }

  function setData(id: string, change: (data: BlockData) => BlockData): void {
    nodes = nodes.map((node) => node.id === id ? { ...node, data: change(node.data) } : node);
    runStatus = {};
  }

  function setOption(id: string, key: string, value: unknown): void {
    setData(id, (data) => ({ ...data, options: { ...data.options, [key]: value } }));
  }

  function setToolValue(key: string, value: string): void {
    if (!selected || !selectedTool) return;
    const values = { ...valuesOf(selected, selectedTool), [key]: value };
    const options = toolOptions(selectedTool, values);
    setData(selected.id, (data) => ({ ...data, options }));
  }

  // Opening the editor.

  function startNode(position = { x: 0, y: 80 }): Node<BlockData> {
    return { id: START, type: 'start', position, deletable: false, data: { toolId: START, options: {} } };
  }

  function openEditor(): void {
    editing = true;
    selectedId = START;
    paletteQuery = '';
    message = '';
    error = '';
    wireHint = '';
    testText = '';
    testFile = null;
    runOutputs = [];
    runStatus = {};
    runFailed = false;
  }

  function newFlow(): void {
    currentId = '';
    currentVersion = 0;
    flowName = '';
    enabled = false;
    trigger = { kind: 'manual' };
    inputType = 'file/image';
    nodes = [startNode()];
    edges = [];
    openEditor();
  }

  function useTemplate(template: Template): void {
    currentId = '';
    currentVersion = 0;
    flowName = template.name;
    enabled = false;
    trigger = structuredClone(template.trigger);
    inputType = template.input;
    const canvas = fromTemplate(template);
    nodes = canvas.nodes.map((node) => {
      const tool = node.type === 'tool' ? allTools.find((item) => item.id === node.data.toolId) : undefined;
      const options = tool ? toolOptions(tool, { ...defaultUiValues(tool.ui), ...Object.fromEntries(Object.entries(node.data.options).map(([k, v]) => [k, String(v)])) }) : node.data.options;
      return { ...node, ...(node.id === START ? { deletable: false } : {}), data: { ...node.data, options } };
    });
    edges = canvas.edges;
    openEditor();
    message = 'Pick the folders and files the blocks ask for (the list under the canvas says which), then save and switch the flow on.';
  }

  function editFlow(entry: FlowEntry): void {
    const { pipeline, settings } = entry;
    currentId = pipeline.id;
    currentVersion = pipeline.version;
    flowName = pipeline.name || pipeline.id;
    enabled = settings.enabled;
    trigger = $state.snapshot(settings.trigger) as Trigger;
    inputType = settings.layout?.input ?? guessInput(pipeline);
    const canvas = fromPipeline(pipeline, settings.layout, keyOf);
    nodes = canvas.nodes.map((node) => (node.id === START ? { ...node, deletable: false } : node)) as Node<BlockData>[];
    edges = canvas.edges;
    openEditor();
  }

  function guessInput(pipeline: Pipeline): string {
    if (!pipeline.nodes.some((node) => node.inputs.some((input) => input.kind === 'external'))) return 'none';
    // The first tool decides (logic blocks pass anything on).
    const first = pipeline.nodes.find((node) => node.link || !isLogic(node.toolId ?? ''));
    const tool = first && allTools.find((item) => item.id === keyOf(first));
    return tool?.inputs.map((type) => type.replace(/\[\]$/, '')).find((type) => type !== 'file/any' && type !== 'file/media') ?? 'file/image';
  }

  function closeEditor(): void {
    editing = false;
    void refresh();
  }

  // Building on the canvas.

  function addBlock(toolId: string, kind: 'tool' | 'logic', link?: BlockData['link']): void {
    const from = selected ?? nodes.find((node) => node.id === START)!;
    const id = freshId(kind === 'logic' ? logicName(toolId) : allTools.find((tool) => tool.id === toolId)?.name ?? toolId, canvasNodes);
    const below = nodes.filter((node) => Math.abs(node.position.x - (from.position.x + 260)) < 130).length;
    const tool = kind === 'tool' ? allTools.find((item) => item.id === toolId) : undefined;
    const options: Record<string, unknown> = kind === 'logic'
      ? BLOCK_DEFAULTS[toolId] ? structuredClone(BLOCK_DEFAULTS[toolId]) : {}
      : tool ? toolOptions(tool, defaultUiValues(tool.ui)) : {};
    const node: Node<BlockData> = { id, type: kind, position: { x: from.position.x + 260, y: from.position.y + below * 140 }, data: { toolId, options, ...(link ? { link } : {}) } };
    nodes = [...nodes, node];
    const handle = 'out-0';
    const canWire = !(from.id === START && inputType === 'none')
      && !connectionProblem(from.id, handle, id, [...canvasNodes, node as unknown as CanvasNode], canvasEdges, allTools, inputType);
    if (canWire) edges = [...edges, { id: edgeId(from.id, handle, id), source: from.id, target: id, sourceHandle: handle, targetHandle: 'in' }];
    selectedId = id;
    runStatus = {};
  }

  function addTool(tool: ToolSummary): void {
    const peer = peerFor(tool.id);
    addBlock(tool.id, 'tool', peer ? { app: peer.app, action: peer.action, version: peer.version } : undefined);
  }

  function removeSelected(): void {
    if (!selected || selected.id === START) return;
    const id = selected.id;
    nodes = nodes.filter((node) => node.id !== id);
    edges = edges.filter((edge) => edge.source !== id && edge.target !== id);
    selectedId = START;
  }

  function isValidConnection(connection: Edge | Connection): boolean {
    const problem = connectionProblem(connection.source, connection.sourceHandle ?? 'out-0', connection.target, canvasNodes, canvasEdges, allTools, inputType);
    wireHint = problem;
    return !problem;
  }

  function onconnect(connection: Connection): void {
    wireHint = '';
    runStatus = {};
    // Name the new wire like the ones the page draws, so it is easy to find.
    edges = edges.map((edge) => edge.source === connection.source && edge.target === connection.target && (edge.sourceHandle ?? 'out-0') === (connection.sourceHandle ?? 'out-0')
      ? { ...edge, id: edgeId(connection.source, connection.sourceHandle ?? 'out-0', connection.target), targetHandle: 'in' } : edge);
  }

  // What the connected apps announce, for "When another Arcade app…".
  let appEvents = $state<AppEventChoice[]>([]);
  $effect(() => { void availableAppEvents().then((list) => { appEvents = list; }).catch(() => {}); });

  function setTrigger(kind: Trigger['kind']): void {
    const first = appEvents[0];
    trigger = kind === 'folder' ? { kind, path: '', pattern: '' }
      : kind === 'schedule' ? { kind, every: { unit: 'day', at: '09:00' } }
      : kind === 'clipboard' ? { kind, contains: '' }
      : kind === 'app_event' ? { kind, app: first?.app ?? '', event: first?.event ?? '', title: first?.title ?? '' }
      : { kind };
    const choices = inputChoices;
    if (!choices.includes(inputType)) setInput(choices[0] ?? 'none');
  }

  function setInput(type: string): void {
    inputType = type;
    if (type === 'none') edges = edges.filter((edge) => edge.source !== START);
    runStatus = {};
  }

  function setEvery(every: Every): void {
    if (trigger.kind === 'schedule') trigger = { ...trigger, every };
  }

  function everyFor(unit: string): Every {
    if (unit === 'minutes') return { unit, n: 30 };
    if (unit === 'hours') return { unit, n: 1 };
    if (unit === 'week') return { unit, day: 0, at: '09:00' };
    return { unit: 'day', at: '09:00' };
  }

  async function pickTriggerFolder(): Promise<void> {
    const path = await chooseFlowFolder().catch((cause) => { error = errorMessage(cause); return null; });
    if (path && trigger.kind === 'folder') trigger = { ...trigger, path };
  }

  async function pickAppendFile(id: string): Promise<void> {
    const path = await chooseFlowFile().catch((cause) => { error = errorMessage(cause); return null; });
    if (path) setOption(id, 'file', path);
  }

  async function pickSaveFolder(id: string): Promise<void> {
    const path = await chooseFlowFolder().catch((cause) => { error = errorMessage(cause); return null; });
    if (path) setOption(id, 'folder', path);
  }

  // Saving and running.

  async function save(): Promise<Pipeline | null> {
    if (problems.length) { error = problems[0]; return null; }
    saving = true;
    error = '';
    message = '';
    try {
      const existing = flows.find((entry) => entry.pipeline.id === flowId);
      if (!currentId && existing) { error = `There is already a flow called ${existing.pipeline.name || existing.pipeline.id}. Choose another name.`; return null; }
      const version = existing ? Math.max(currentVersion, existing.pipeline.version) + 1 : 1;
      const saved = await savePipeline(toPipeline(flowId, flowName.trim(), version, canvasNodes, canvasEdges));
      const settings: FlowSettings = { enabled, trigger, layout: layoutOf(canvasNodes, inputType), runs: [] };
      try {
        await setFlowSettings(saved.id, settings);
      } catch (cause) {
        // Switching on asks to allow what the flow can do; saying no keeps it off.
        enabled = false;
        await setFlowSettings(saved.id, { ...settings, enabled: false });
        error = errorMessage(cause);
      }
      currentId = saved.id;
      currentVersion = saved.version;
      if (!error) message = `${saved.name} saved${enabled ? ' and on' : ''}.`;
      onToolsChanged(await listTools());
      return saved;
    } catch (cause) {
      error = errorMessage(cause);
      return null;
    } finally {
      saving = false;
    }
  }

  async function chooseTestFile(): Promise<void> {
    const chosen = await selectFiles().catch((cause) => { error = errorMessage(cause); return [] as SelectedFile[]; });
    if (chosen.length) testFile = chosen[0];
  }

  async function testRun(): Promise<void> {
    if (running) return;
    const needsFile = inputType.startsWith('file/');
    if (needsFile && !testFile) { error = 'Choose a file to test with.'; return; }
    const saved = await save();
    if (!saved) return;
    running = true;
    runOutputs = [];
    runStatus = {};
    runFailed = false;
    const inputs: ToolInput[] = inputType === 'none' ? [] : needsFile && testFile
      ? [{ kind: 'artifact', value: testFile.token, mime: fileInputMime(testFile) }]
      : [{ kind: inputType.includes('/url') ? 'url' : 'text', value: testText, mime: inputType }];
    try {
      requestId = crypto.randomUUID();
      const result = await runPipeline(requestId, saved.id, inputs);
      const status: Record<string, 'ok' | 'skipped'> = {};
      for (const id of saved.outputNodes) status[id] = (result[id] ?? []).length ? 'ok' : 'skipped';
      runStatus = status;
      runOutputs = saved.outputNodes.filter((id) => (result[id] ?? []).length).map((id) => ({ node: id, outputs: result[id] }));
      message = runOutputs.length ? 'Test run finished.' : 'Test run finished. No block made a result (an If may have sent the input the other way).';
    } catch (cause) {
      runFailed = true;
      error = errorMessage(cause);
    } finally {
      running = false;
      requestId = '';
    }
  }

  // The list.

  async function toggle(entry: FlowEntry): Promise<void> {
    busyId = entry.pipeline.id;
    listError = '';
    try {
      const settings = await setFlowSettings(entry.pipeline.id, { ...entry.settings, enabled: !entry.settings.enabled });
      flows = flows.map((item) => item.pipeline.id === entry.pipeline.id ? { ...item, settings } : item);
    } catch (cause) {
      listError = errorMessage(cause);
    } finally {
      busyId = '';
    }
  }

  async function runNow(entry: FlowEntry): Promise<void> {
    busyId = entry.pipeline.id;
    listError = '';
    try {
      requestId = crypto.randomUUID();
      await runPipeline(requestId, entry.pipeline.id, []);
    } catch (cause) {
      listError = errorMessage(cause);
    } finally {
      busyId = '';
      requestId = '';
    }
  }

  async function remove(entry: FlowEntry): Promise<void> {
    busyId = entry.pipeline.id;
    listError = '';
    try {
      await deletePipeline(entry.pipeline.id);
      flows = flows.filter((item) => item.pipeline.id !== entry.pipeline.id);
      onToolsChanged(await listTools());
    } catch (cause) {
      listError = errorMessage(cause);
    } finally {
      busyId = '';
    }
  }

  function takesInput(entry: FlowEntry): boolean {
    return entry.pipeline.nodes.some((node) => node.inputs.some((input) => input.kind === 'external'));
  }

  async function copy(value: string): Promise<void> {
    await copyText(value).catch(() => { error = 'Clipboard access is unavailable.'; });
  }
</script>

{#if !editing}
  <section class="flows" aria-label="Flows">
    <div class="pipeline-toolbar"><p>Blocks joined by wires. A flow can run by itself: when a file lands in a folder, on a schedule, or when you copy text.</p><button class="pipeline-primary-button" onclick={newFlow}><Icon name="plus" size={15} />New flow</button></div>
    {#if listError}<div class="field-error" role="alert">{listError}</div>{/if}
    {#if loading}<div class="catalog-loading"><span class="spinner"></span><span>Loading flows…</span></div>
    {:else if flows.length}
      <div class="flow-list">
        {#each flows as entry (entry.pipeline.id)}
          {@const last = entry.settings.runs[0]}
          <article class="flow-card">
            <div class="flow-card-top">
              <span class="pipeline-card-icon"><Icon name="sparkle" size={18} /></span>
              <div class="flow-card-copy"><strong>{entry.pipeline.name || entry.pipeline.id}</strong><span>{describeTrigger(entry.settings.trigger)}</span></div>
              <label class="switch" title={entry.settings.enabled ? 'On' : 'Off'}><input type="checkbox" role="switch" checked={entry.settings.enabled} disabled={busyId === entry.pipeline.id || entry.settings.trigger.kind === 'manual'} onchange={() => void toggle(entry)} aria-label={`${entry.pipeline.name || entry.pipeline.id} runs by itself`} /><span aria-hidden="true"></span></label>
            </div>
            <small class="flow-blocks">{entry.pipeline.nodes.map((node) => node.link ? node.link.action : node.toolId && isLogic(node.toolId) ? logicName(node.toolId) : allTools.find((tool) => tool.id === keyOf(node))?.name ?? keyOf(node)).join(' → ')}</small>
            {#if last}<small class="flow-last" class:failed={!last.ok}><Icon name={last.ok ? 'check' : 'alert'} size={12} />{last.message} · {timeAgo(last.at)}</small>{/if}
            <div class="flow-card-actions">
              <button class="quiet-button" onclick={() => editFlow(entry)}><Icon name="edit" size={14} /><span>Edit</span></button>
              {#if !takesInput(entry)}<button class="quiet-button" disabled={busyId === entry.pipeline.id} onclick={() => void runNow(entry)}><Icon name="play" size={14} /><span>Run now</span></button>{/if}
              <button class="icon-button" aria-label={`Delete flow ${entry.pipeline.name || entry.pipeline.id}`} disabled={busyId === entry.pipeline.id} onclick={() => void remove(entry)}><Icon name="trash" size={14} /></button>
            </div>
            {#if takesInput(entry)}<ResultActions toolId={`arcade.pipeline.${entry.pipeline.id}`} />{/if}
          </article>
        {/each}
      </div>
    {:else}
      <div class="pipeline-empty"><span class="pipeline-empty-icon"><Icon name="sparkle" size={23} /></span><strong>No flows yet</strong><span>Start from a template below, or build one with New flow.</span></div>
    {/if}
    {#if templates.length}
      <section class="catalog-section" aria-labelledby="flow-templates">
        <div class="catalog-section-heading"><div><h2 id="flow-templates">Start from a template</h2><span>Change anything after you pick one</span></div></div>
        <div class="template-grid">
          {#each templates as template (template.id)}
            <button class="template-card" onclick={() => useTemplate(template)}><strong>{template.name}</strong><span>{template.description}</span></button>
          {/each}
        </div>
      </section>
    {/if}
    <ActivityList />
  </section>
{:else}
  <section class="flow-editor" aria-label="Flow editor">
    <div class="editor-bar">
      <button class="quiet-button" onclick={closeEditor}><Icon name="back" size={14} /><span>Flows</span></button>
      <input class="flow-name" bind:value={flowName} maxlength="100" placeholder="Name this flow" aria-label="Flow name" />
      <label class="switch-row"><span class="switch"><input type="checkbox" role="switch" bind:checked={enabled} disabled={trigger.kind === 'manual'} aria-label="Runs by itself" /><span aria-hidden="true"></span></span><span>{trigger.kind === 'manual' ? 'Runs when you start it' : enabled ? 'On' : 'Off'}</span></label>
      <button class="quiet-button" disabled={saving} onclick={() => void save()}><Icon name="check" size={14} /><span>{saving ? 'Saving…' : 'Save'}</span></button>
      <button class="pipeline-primary-button" disabled={saving || running} onclick={() => void testRun()}>{#if running}<span class="spinner"></span><span>Running…</span>{:else}<Icon name="play" size={14} /><span>Test run</span>{/if}</button>
    </div>

    <div class="editor-grid">
      <aside class="palette" aria-label="Blocks">
        <input type="search" bind:value={paletteQuery} placeholder="Find a block" aria-label="Find a block" />
        {#each [['Logic', LOGIC_BLOCKS], ['Results', OUTPUT_BLOCKS]] as [caption, ids] (caption)}
          <div class="palette-group" role="group" aria-label={String(caption)}>
            <span class="palette-caption">{caption}</span>
            {#each ids as id (id)}
              <button class="palette-item" onclick={() => addBlock(id, 'logic')}><Icon name={logicIcon(id)} size={13} /><span>{logicName(id)}</span></button>
            {/each}
          </div>
        {/each}
        <div class="palette-group" role="group" aria-label="Tools">
          <span class="palette-caption">Tools{selected ? ` · after ${selected.id === START ? 'Start' : selected.type === 'logic' ? logicName(selected.data.toolId) : selectedTool?.name ?? ''}` : ''}</span>
          {#each palette as { tool, fits } (tool.id)}
            <button class="palette-item" class:dim={!fits} title={`${tool.inputs.map(typeLabel).join(', ') || 'No input'} → ${tool.outputs.map(typeLabel).join(', ')}`} onclick={() => addTool(tool)}><Icon name="sparkle" size={13} /><span>{tool.name}</span></button>
          {/each}
        </div>
      </aside>

      <div class="canvas" aria-label="Canvas: drag blocks, draw wires from a right dot to a left dot">
        <SvelteFlow bind:nodes bind:edges {nodeTypes} {isValidConnection} {onconnect} fitView fitViewOptions={{ padding: 0.15, maxZoom: 1 }} minZoom={0.3} maxZoom={1.6}
          onnodeclick={({ node }) => { selectedId = node.id; }} onpaneclick={() => { selectedId = ''; }}
          defaultEdgeOptions={{ animated: running }} proOptions={{ hideAttribution: true }}>
          <Background gap={20} />
          <Controls showLock={false} />
        </SvelteFlow>
        {#if wireHint}<div class="wire-hint" role="status">{wireHint}</div>{/if}
      </div>

      <aside class="inspector" aria-label="Selected block">
        {#if !selected}
          <p class="hint">Select a block to change it. Add blocks from the list; each new block is wired after the one you selected.</p>
        {:else if selected.id === START}
          <h3>Start</h3>
          <label for="flow-trigger">Starts</label>
          <select id="flow-trigger" value={trigger.kind} onchange={(event) => setTrigger((event.currentTarget as HTMLSelectElement).value as Trigger['kind'])}>
            <option value="manual">When I run it</option>
            <option value="folder">When a file lands in a folder</option>
            <option value="schedule">On a schedule</option>
            <option value="clipboard">When I copy text</option>
            <option value="startup">When Box starts</option>
            <option value="app_event">When another Arcade app…</option>
          </select>
          {#if trigger.kind === 'folder'}
            <button class="quiet-button wide" onclick={() => void pickTriggerFolder()}><Icon name="folder" size={14} /><span>{trigger.path || 'Choose a folder'}</span></button>
            <label for="flow-pattern">Only names like</label>
            <input id="flow-pattern" value={trigger.pattern} placeholder="*.pdf (empty: every file)" oninput={(event) => { if (trigger.kind === 'folder') trigger = { ...trigger, pattern: (event.currentTarget as HTMLInputElement).value }; }} />
            <small>Box waits until a new file stops growing, and skips unfinished downloads and the files it saved itself.</small>
          {:else if trigger.kind === 'schedule'}
            {@const every = trigger.every}
            <label for="flow-every">Every</label>
            <select id="flow-every" value={every.unit} onchange={(event) => setEvery(everyFor((event.currentTarget as HTMLSelectElement).value))}>
              <option value="minutes">Minutes</option><option value="hours">Hours</option><option value="day">Day</option><option value="week">Week</option>
            </select>
            {#if every.unit === 'minutes' || every.unit === 'hours'}
              <label for="flow-n">How many {every.unit}</label>
              <input id="flow-n" type="number" min="1" max={every.unit === 'minutes' ? 10080 : 168} value={every.n} oninput={(event) => setEvery({ ...every, n: Math.max(1, Number((event.currentTarget as HTMLInputElement).value) || 1) } as Every)} />
            {:else}
              {#if every.unit === 'week'}
                <label for="flow-day">On</label>
                <select id="flow-day" value={String(every.day)} onchange={(event) => setEvery({ ...every, day: Number((event.currentTarget as HTMLSelectElement).value) })}>{#each DAYS as day, index (day)}<option value={String(index)}>{day}</option>{/each}</select>
              {/if}
              <label for="flow-at">At</label>
              <input id="flow-at" type="time" value={every.at} oninput={(event) => setEvery({ ...every, at: (event.currentTarget as HTMLInputElement).value } as Every)} />
            {/if}
            <small>Box has to be running. A time it missed is not caught up.</small>
          {:else if trigger.kind === 'app_event'}
            {#if appEvents.length}
              <label for="flow-app-event">Event</label>
              <select id="flow-app-event" value={`${trigger.app} ${trigger.event}`} onchange={(event) => {
                const choice = appEvents.find((item) => `${item.app} ${item.event}` === (event.currentTarget as HTMLSelectElement).value);
                if (choice) trigger = { kind: 'app_event', app: choice.app, event: choice.event, title: choice.title };
              }}>
                {#each appEvents as choice (`${choice.app} ${choice.event}`)}<option value={`${choice.app} ${choice.event}`}>{choice.title}</option>{/each}
              </select>
              <small>The app has to be running; the flow gets what it made (text or files).</small>
            {:else}
              <small>No connected app announces anything yet. Lens, Shelf and Clipboard 1.2 do: update them in Arcade Tools.</small>
            {/if}
          {:else if trigger.kind === 'clipboard'}
            <label for="flow-contains">Only text containing</label>
            <input id="flow-contains" value={trigger.contains} placeholder="(empty: any text)" oninput={(event) => { if (trigger.kind === 'clipboard') trigger = { ...trigger, contains: (event.currentTarget as HTMLInputElement).value }; }} />
          {/if}
          <label for="flow-input">Input</label>
          <select id="flow-input" value={inputType} disabled={inputChoices.length < 2} onchange={(event) => setInput((event.currentTarget as HTMLSelectElement).value)}>
            {#each inputChoices as choice (choice)}<option value={choice}>{choice === 'none' ? 'No input' : typeLabel(choice)}</option>{/each}
          </select>
        {:else if selected.type === 'logic'}
          <h3>{logicName(selected.data.toolId)}</h3>
          {#if selected.data.toolId === LOGIC.if}
            {@const test = (selected.data.options.test ?? { field: 'extension', op: 'is', value: '' }) as { field: string; op: string; value: string }}
            <p class="hint">Sends its input out of Yes when the test holds, and out of No when it doesn't.</p>
            <label for="if-field">Check the</label>
            <select id="if-field" value={test.field} onchange={(event) => setOption(selected.id, 'test', { ...test, field: (event.currentTarget as HTMLSelectElement).value })}>{#each Object.entries(FIELDS) as [value, label] (value)}<option {value}>{label}</option>{/each}</select>
            <select aria-label="How" value={test.op} onchange={(event) => setOption(selected.id, 'test', { ...test, op: (event.currentTarget as HTMLSelectElement).value })}>{#each Object.entries(OPS).filter(([op]) => test.field === 'size' ? ['is', 'is_not', 'greater', 'less'].includes(op) : true) as [value, label] (value)}<option {value}>{label}</option>{/each}</select>
            <input aria-label="Value" value={test.value} placeholder={test.field === 'size' ? '5 MB' : test.field === 'extension' ? 'pdf' : ''} oninput={(event) => setOption(selected.id, 'test', { ...test, value: (event.currentTarget as HTMLInputElement).value })} />
          {:else if selected.data.toolId === LOGIC.wait}
            <label for="wait-seconds">Wait, in seconds</label>
            <input id="wait-seconds" type="number" min="0" max="86400" value={Number(selected.data.options.seconds ?? 0)} oninput={(event) => setOption(selected.id, 'seconds', Math.min(86400, Math.max(0, Number((event.currentTarget as HTMLInputElement).value) || 0)))} />
          {:else if selected.data.toolId === LOGIC.merge}
            <p class="hint">Wire two or more blocks into Merge; it passes on whichever result arrives. Use it to join the Yes and No sides of an If.</p>
          {:else if selected.data.toolId === LOGIC.move}
            <p class="hint">Moves the file into a folder: it is no longer where it was. When the flow starts from a folder, that's the file that landed there.</p>
            <button class="quiet-button wide" onclick={() => void pickSaveFolder(selected.id)}><Icon name="folder" size={14} /><span>{String(selected.data.options.folder || 'Choose a folder')}</span></button>
            <label for="move-pattern">New name (optional)</label>
            <input id="move-pattern" value={String(selected.data.options.pattern ?? '')} placeholder={'{date} {name}'} oninput={(event) => setOption(selected.id, 'pattern', (event.currentTarget as HTMLInputElement).value)} />
            <small>{'{name}'}, {'{date}'}, {'{time}'}; the extension stays. Empty keeps the name.</small>
            <label class="check"><input type="checkbox" checked={selected.data.options.ifExists === 'replace'} onchange={(event) => setOption(selected.id, 'ifExists', (event.currentTarget as HTMLInputElement).checked ? 'replace' : 'rename')} />Replace a file with the same name</label>
          {:else if selected.data.toolId === LOGIC.rename}
            <p class="hint">Renames the file where it is. A name that is taken gets (2), (3)…</p>
            <label for="rename-pattern">New name</label>
            <input id="rename-pattern" value={String(selected.data.options.pattern ?? '')} placeholder={'{date} {name}'} oninput={(event) => setOption(selected.id, 'pattern', (event.currentTarget as HTMLInputElement).value)} />
            <small>{'{name}'} the old name, {'{date}'}, {'{time}'}; the extension stays.</small>
          {:else if selected.data.toolId === LOGIC.append}
            <p class="hint">Adds one line to the end of a text or CSV file each time the flow runs, then passes its input on.</p>
            <button class="quiet-button wide" onclick={() => void pickAppendFile(selected.id)}><Icon name="file" size={14} /><span>{String(selected.data.options.file || 'Choose a file')}</span></button>
            <label for="append-line">Line</label>
            <input id="append-line" value={String(selected.data.options.line ?? '')} oninput={(event) => setOption(selected.id, 'line', (event.currentTarget as HTMLInputElement).value)} />
            <small>{'{text}'} the text or file name, {'{name}'}, {'{date}'}, {'{time}'}.</small>
          {:else if selected.data.toolId === LOGIC.notify}
            <label for="notify-title">Title</label>
            <input id="notify-title" value={String(selected.data.options.title ?? '')} oninput={(event) => setOption(selected.id, 'title', (event.currentTarget as HTMLInputElement).value)} />
            <label for="notify-message">Message</label>
            <input id="notify-message" value={String(selected.data.options.message ?? '')} oninput={(event) => setOption(selected.id, 'message', (event.currentTarget as HTMLInputElement).value)} />
            <small>{'{text}'} the text or file name, {'{name}'}, {'{date}'}, {'{time}'}.</small>
          {:else if selected.data.toolId === LOGIC.open}
            <p class="hint">Opens the file, or a web link, in its usual app. Then passes it on.</p>
          {:else if selected.data.toolId === LOGIC.save}
            <p class="hint">Copies its input into a folder (text as a .txt file) and passes the copy on. A name that is taken gets (2), (3)…</p>
            <button class="quiet-button wide" onclick={() => void pickSaveFolder(selected.id)}><Icon name="folder" size={14} /><span>{String(selected.data.options.folder || 'Choose a folder')}</span></button>
            <label class="check"><input type="checkbox" checked={selected.data.options.ifExists === 'replace'} onchange={(event) => setOption(selected.id, 'ifExists', (event.currentTarget as HTMLInputElement).checked ? 'replace' : 'rename')} />Replace a file with the same name</label>
          {/if}
          <button class="quiet-button danger" onclick={removeSelected}><Icon name="trash" size={14} /><span>Remove block</span></button>
        {:else}
          <h3>{selectedTool?.name ?? selected.data.toolId}</h3>
          {#if selected.data.link}
            {@const peer = peerFor(selected.data.toolId)}
            {#if peer && peer.version !== selected.data.link.version}<p class="field-error">This app's action changed. <button class="quiet-button" onclick={() => setData(selected.id, (data) => ({ ...data, link: { ...data.link!, version: peer.version } }))}>Use the current one</button></p>{/if}
            <label for="peer-options">Options (JSON)</label>
            <textarea id="peer-options" rows="4" value={JSON.stringify(selected.data.options, null, 2)} onchange={(event) => { try { const value = JSON.parse((event.currentTarget as HTMLTextAreaElement).value || '{}'); if (value && typeof value === 'object' && !Array.isArray(value)) setData(selected.id, (data) => ({ ...data, options: value })); } catch { error = 'Options must be a JSON object.'; } }}></textarea>
          {:else if selectedTool?.ui}
            <StandardToolForm ui={selectedTool.ui} values={valuesOf(selected, selectedTool)} idPrefix={`flow-${selected.id}`} allowDirectory={false} onValueChange={setToolValue} />
          {:else}
            <p class="field-error">This tool is not installed.</p>
          {/if}
          <button class="quiet-button danger" onclick={removeSelected}><Icon name="trash" size={14} /><span>Remove block</span></button>
        {/if}
      </aside>
    </div>

    <div class="editor-foot">
      {#if inputType.startsWith('file/')}
        <button class="quiet-button" onclick={() => void chooseTestFile()}><Icon name="file" size={14} /><span>{testFile ? `Test with ${testFile.name}` : 'Choose a file to test with'}</span></button>
      {:else if inputType !== 'none'}
        <textarea class="test-text" rows="2" bind:value={testText} placeholder="Text to test with" aria-label="Text to test with"></textarea>
      {/if}
      {#if running}<button class="quiet-button" onclick={() => void cancelResultLinkAction(requestId)}>Stop</button>{/if}
    </div>
    {#if problems.length}<ul class="problems" aria-label="Still to do">{#each problems as problem (problem)}<li>{problem}</li>{/each}</ul>
    {:else if keepsNothing}<p class="hint warn">This flow runs by itself but keeps nothing: add a Results block (Save to folder, Move, Add to a file, Notify…) at the end.</p>{/if}
    {#if error}<div class="field-error" role="alert">{error}</div>{/if}
    {#if message}<div class="pipeline-message" role="status">{message}</div>{/if}
    {#each runOutputs as { node, outputs } (node)}
      <section class="run-output" aria-label={`Result of ${node}`}>
        <strong>{node}</strong>
        {#each outputs as output, index (`${output.value}-${index}`)}
          {#if output.kind === 'text' || output.mime.startsWith('text/') || output.mime.includes('json')}
            <pre class="output-text">{output.value}</pre><button class="copy-button" onclick={() => void copy(output.value)}><Icon name="copy" size={13} /> Copy</button>
          {:else}
            <div class="artifact-actions"><span>{typeLabel(output.mime)}</span><button class="quiet-button" onclick={() => void openArtifact(output.value)}><Icon name="external" size={14} /><span>Open</span></button><button class="quiet-button" onclick={() => void revealArtifact(output.value)}><Icon name="folder" size={14} /><span>Show in folder</span></button></div>
          {/if}
        {/each}
      </section>
    {/each}
  </section>
{/if}

<style>
  .flow-list { display: grid; grid-template-columns: repeat(auto-fill, minmax(min(100%, 300px), 1fr)); gap: 12px; margin-block: 14px 24px; }
  .flow-card { display: grid; gap: 8px; padding: 14px; border: 1px solid var(--line); border-radius: 14px; background: var(--surface-1); }
  .flow-card-top { display: flex; align-items: center; gap: 10px; min-width: 0; }
  .flow-card-copy { display: grid; flex: 1; min-width: 0; }
  .flow-card-copy strong, .flow-card-copy span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .flow-card-copy span, .flow-blocks { color: var(--ink-3); font-size: var(--fs-small); }
  .flow-blocks { overflow-wrap: anywhere; }
  .flow-last { display: flex; align-items: center; gap: 5px; color: var(--ok-ink); font-size: var(--fs-small); }
  .flow-last.failed { color: var(--danger-ink); }
  .flow-card-actions { display: flex; flex-wrap: wrap; align-items: center; gap: 4px; margin: 0 -10px -4px; }
  .flow-card-actions .icon-button { margin-left: auto; }
  .template-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(min(100%, 220px), 1fr)); gap: 10px; margin-top: 10px; }
  .template-card { display: flex; flex-direction: column; gap: 4px; padding: 12px; border: 1px dashed var(--line-strong); border-radius: 12px; color: var(--ink); background: transparent; text-align: left; cursor: pointer; }
  .template-card:hover { background: var(--hover); }
  .template-card span { color: var(--ink-3); font-size: var(--fs-small); }

  .switch { position: relative; display: inline-block; flex: none; width: 36px; height: 20px; }
  .switch input { position: absolute; inset: 0; z-index: 1; width: 100%; height: 100%; margin: 0; opacity: 0; cursor: pointer; }
  .switch span { position: absolute; inset: 0; border-radius: 999px; background: var(--line-strong); transition: background-color 120ms ease; }
  .switch span::after { content: ''; position: absolute; top: 2px; left: 2px; width: 16px; height: 16px; border-radius: 50%; background: var(--surface-1); transition: transform 120ms ease; }
  .switch input:checked + span { background: var(--primary); }
  .switch input:checked + span::after { transform: translateX(16px); }
  .switch input:disabled + span { opacity: 0.45; }
  .switch input:focus-visible + span { outline: 2px solid var(--ring); outline-offset: 2px; }
  .switch-row { display: inline-flex; align-items: center; gap: 8px; color: var(--ink-2); font-size: var(--fs-small); white-space: nowrap; }

  .flow-editor { display: grid; gap: 10px; min-width: 0; }
  .flow-editor :is(input:not([type='checkbox']), select, textarea) { min-width: 0; min-height: 32px; padding: 0 10px; border: 1px solid var(--field-line); border-radius: 8px; color: var(--ink); background-color: var(--field-bg); font-size: var(--fs-body); }
  .flow-editor textarea { padding: 6px 10px; resize: vertical; }
  .flow-editor select { appearance: none; -webkit-appearance: none; padding-right: 28px; cursor: pointer; background-image: url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='10' height='6' fill='none' stroke='%238e8e93' stroke-width='1.5' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M1 1l4 4 4-4'/%3E%3C/svg%3E"); background-repeat: no-repeat; background-position: right 10px center; }
  .flow-editor :is(input, select, textarea):focus-visible { border-color: var(--field-focus); }
  .editor-bar .pipeline-primary-button { display: inline-flex; align-items: center; white-space: nowrap; }
  .editor-bar { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
  .flow-editor .flow-name { flex: 1 1 180px; min-height: 34px; border-color: transparent; background-color: transparent; font-size: var(--fs-heading); font-weight: 600; }
  .flow-editor .flow-name:hover, .flow-editor .flow-name:focus-visible { border-color: var(--field-line); background-color: var(--field-bg); }
  .editor-grid { display: grid; grid-template-columns: 200px minmax(0, 1fr) 260px; gap: 10px; height: clamp(420px, calc(100vh - 260px), 900px); min-height: 0; }
  .palette, .inspector { display: flex; flex-direction: column; gap: 6px; min-height: 0; padding: 10px; overflow: auto; border: 1px solid var(--line); border-radius: 12px; background: var(--surface-1); }
  .palette-group { display: grid; gap: 2px; }
  .palette-caption { margin-top: 6px; color: var(--ink-3); font-size: var(--fs-caption); }
  .palette-item { display: flex; align-items: center; gap: 7px; min-height: 28px; padding: 3px 7px; border: 0; border-radius: 7px; color: var(--ink); background: transparent; font-size: var(--fs-small); text-align: left; cursor: pointer; }
  .palette-item span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .palette-item:hover { background: var(--hover); }
  .palette-item.dim { color: var(--ink-3); }
  .canvas { position: relative; min-width: 0; min-height: 0; overflow: hidden; border: 1px solid var(--line); border-radius: 12px; background: var(--sunken); }
  .canvas :global(.svelte-flow) { --xy-background-color: var(--sunken); --xy-edge-stroke: var(--ink-3); --xy-edge-stroke-selected: var(--accent); --xy-controls-button-background-color: var(--surface-1); --xy-controls-button-color: var(--ink-2); --xy-controls-button-border-color: var(--line); }
  .wire-hint { position: absolute; bottom: 10px; left: 50%; max-width: 90%; padding: 6px 10px; border-radius: 8px; color: var(--warn-ink); background: var(--warn-soft); font-size: var(--fs-small); transform: translateX(-50%); }
  .inspector h3 { margin: 0 0 4px; font-size: var(--fs-body); }
  .inspector label { color: var(--ink-2); font-size: var(--fs-small); }
  .inspector small, .hint { color: var(--ink-3); font-size: var(--fs-small); }
  .hint.warn { color: var(--warn-ink); }
  .inspector .wide { justify-content: flex-start; width: 100%; overflow: hidden; }
  .inspector .wide span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .inspector .danger { align-self: flex-start; margin-top: 8px; color: var(--danger-ink); }
  .check { display: flex; align-items: center; gap: 6px; }
  .editor-foot { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
  .test-text { flex: 1 1 260px; min-width: 0; }
  .problems { margin: 0; padding-left: 18px; color: var(--warn-ink); font-size: var(--fs-small); }
  .run-output { display: grid; gap: 6px; padding: 10px; border: 1px solid var(--line); border-radius: 12px; }
  .run-output .artifact-actions { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; color: var(--ink-2); font-size: var(--fs-small); }

  @media (max-width: 980px) {
    .editor-grid { grid-template-columns: minmax(0, 1fr); grid-template-rows: auto minmax(360px, 60vh) auto; height: auto; }
    .palette { flex-direction: row; flex-wrap: wrap; max-height: 170px; }
    .palette > input { flex: 1 1 100%; }
    .palette-group { display: flex; flex-wrap: wrap; gap: 4px; }
    .palette-caption { flex: 1 1 100%; }
  }
</style>
