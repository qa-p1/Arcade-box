<script lang="ts">
  // One block on the Flows canvas: Start, a tool, or a logic block. Dots on the left take a wire in; dots on the
  // right send one out (an If block has two: Yes and No).
  import { Handle, Position } from '@xyflow/svelte';
  import Icon from '../Icon.svelte';
  import type { IconName } from '../icon-names';
  import { LOGIC, logicName, type BlockData } from '../flow-model';
  import { flowCanvas } from './context';

  let { id, type, data, selected }: { id: string; type: string; data: BlockData; selected?: boolean } = $props();

  const canvas = flowCanvas();
  const tool = $derived(type === 'tool' ? canvas.tools().find((item) => item.id === data.toolId) : undefined);
  const title = $derived(type === 'start' ? 'Start' : type === 'logic' ? logicName(data.toolId) : tool?.name ?? data.link?.action ?? data.toolId);
  const icon = $derived<IconName>(type === 'start' ? 'play' : data.toolId === LOGIC.if ? 'code' : data.toolId === LOGIC.wait ? 'clock' : data.toolId === LOGIC.merge ? 'layout' : data.toolId === LOGIC.save ? 'folder' : 'sparkle');
  const detail = $derived(canvas.detail(id));
  const status = $derived(canvas.status(id));
  const takesInput = $derived(type !== 'start');
  const sendsOutput = $derived(type !== 'start' || canvas.hasInput());
</script>

<div class="block" class:selected class:start={type === 'start'} class:logic={type === 'logic'} data-status={status}>
  {#if takesInput}<Handle type="target" position={Position.Left} id="in" />{/if}
  <div class="head"><span class="glyph"><Icon name={icon} size={14} /></span><strong>{title}</strong></div>
  {#if detail}<small>{detail}</small>{/if}
  {#if data.toolId === LOGIC.if}
    <span class="side yes">Yes</span><span class="side no">No</span>
    <Handle type="source" position={Position.Right} id="out-0" style="top: 38%" />
    <Handle type="source" position={Position.Right} id="out-1" style="top: 78%" />
  {:else if sendsOutput}
    <Handle type="source" position={Position.Right} id="out-0" />
  {/if}
</div>

<style>
  .block { position: relative; display: grid; gap: 4px; width: 190px; padding: 10px 12px; border: 1px solid var(--line-strong); border-radius: 12px; color: var(--ink); background: var(--surface-1); box-shadow: var(--shadow); font-size: var(--fs-small); }
  .block.start { width: 170px; background: var(--mint-wash); }
  .block.logic { background: var(--surface-2); }
  .block.selected { outline: 2px solid var(--ring); outline-offset: 1px; }
  .block[data-status='ok'] { border-color: var(--ok-ink); }
  .block[data-status='failed'] { border-color: var(--red); }
  .block[data-status='skipped'] { opacity: 0.55; }
  .head { display: flex; align-items: center; gap: 7px; min-width: 0; }
  .head strong { overflow: hidden; font-size: var(--fs-body); text-overflow: ellipsis; white-space: nowrap; }
  .glyph { display: grid; flex: none; place-items: center; width: 24px; height: 24px; border-radius: 7px; color: var(--ink-2); background: var(--sunken); }
  small { overflow: hidden; color: var(--ink-3); display: -webkit-box; -webkit-line-clamp: 2; line-clamp: 2; -webkit-box-orient: vertical; }
  .side { position: absolute; right: 12px; color: var(--ink-3); font-size: var(--fs-caption); }
  .side.yes { top: calc(38% - 8px); }
  .side.no { top: calc(78% - 8px); }
  :global(.svelte-flow__handle) { width: 12px; height: 12px; border: 2px solid var(--surface-1); background: var(--accent); }
</style>
