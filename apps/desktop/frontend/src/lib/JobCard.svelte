<script lang="ts">
  // One card for a job, the same in the Island and on the Jobs page: what it works on, its steps with the current
  // one marked, a bar that only moves forward, the numbers (size, speed, time left), and what to do next.
  import Icon from './Icon.svelte';
  import { copyImageResult, draggableArtifact, invokeResultLinkAction, openToolInIsland, resultLinkActions, type ResultLinkAction } from './arcade';
  import type { JobSnapshot } from './contracts';
  import { estimateSecondsLeft, jobOutputTokens, statsText } from './job-format';
  import { plainError } from './plain-errors';
  import { useBox } from '../box.svelte';

  let { job, onRetry }: { job: JobSnapshot; onRetry?: () => void } = $props();

  const box = useBox();
  const tool = $derived(box.toolById.get(job.toolId));
  const active = $derived(box.jobIsActive(job));
  const detail = $derived(job.detail);
  const title = $derived(detail?.title || tool?.name || job.toolId);
  const steps = $derived(detail?.steps ?? []);
  const percent = $derived(job.progress === null ? null : Math.round(Math.max(0, Math.min(1, job.progress)) * 100));

  // The first reading of the bar, for a time left when the tool doesn't give one.
  let first = $state<{ at: number; progress: number } | null>(null);
  let now = $state(Date.now());
  $effect(() => {
    if (!active || job.progress === null) return;
    if (!first) first = { at: Date.now(), progress: job.progress };
    now = Date.now();
  });
  const estimated = $derived(first && job.progress !== null ? estimateSecondsLeft(first, { at: now, progress: job.progress }) : null);
  const stats = $derived(active ? statsText(detail, estimated) : '');
  const outputs = $derived(jobOutputTokens(job));
  const failed = $derived(job.status === 'failed' || job.status === 'interrupted');
  const tone = $derived(job.status === 'succeeded' ? 'ok' : failed ? 'danger' : job.status === 'cancelled' ? '' : 'warn');
  const note = $derived(
    (job.message && (failed ? plainError(job.message) : job.message))
      || (active ? (job.status === 'queued' ? 'Waiting for the job before it' : 'Working — you can close the Island')
        : job.status === 'failed' ? 'It stopped without saying why'
          : job.status === 'interrupted' ? 'Stopped when Arcade Box closed'
            : job.status === 'cancelled' ? 'Cancelled' : 'Done'),
  );

  // A finished job with one output is a result card (Link 1.4 design/RESULT_CARD.md): drag it out, Copy, Pin, Send to
  // Shelf, Open in Look, Show in folder, and the rest under More. An action whose app is missing or has Link off is
  // left out, never disabled. Actions that send the result off this computer stay in the result view, which asks.
  const CARD_ACTIONS: { key: string; label: string; hint: string; icon: 'pin' | 'archive' | 'eye'; keys: string[] }[] = [
    { key: 'arcade.lens/lens.pin', label: 'Pin', hint: 'P', icon: 'pin', keys: ['p'] },
    { key: 'arcade.shelf/shelf.add', label: 'Send to Shelf', hint: 'S', icon: 'archive', keys: ['s'] },
    { key: 'arcade.look/look.preview', label: 'Open in Look', hint: 'Space', icon: 'eye', keys: [' '] },
  ];
  const resultCard = $derived(job.status === 'succeeded' && outputs.length === 1 && !!job.result);
  const output = $derived(resultCard ? job.result?.outputs.find((o) => o.value === outputs[0]) ?? null : null);
  const copyable = $derived(!!output?.mime.startsWith('image/'));
  let linkActions = $state<ResultLinkAction[]>([]);
  let moreOpen = $state(false);
  let cardMessage = $state('');
  $effect(() => {
    const result = resultCard ? job.result : null;
    if (!result) { linkActions = []; return; }
    let cancelled = false;
    void resultLinkActions(result.outputs, job.toolId, null)
      .then((actions) => { if (!cancelled) linkActions = actions.filter((a) => a.enabled && !a.confirm && !a.forTool); })
      .catch(() => {});
    return () => { cancelled = true; };
  });
  const cardActions = $derived(CARD_ACTIONS.flatMap((c) => {
    const action = linkActions.find((a) => a.key === c.key);
    return action ? [{ ...c, action }] : [];
  }));
  const moreActions = $derived(linkActions.filter((a) => !CARD_ACTIONS.some((c) => c.key === a.key)));

  async function runLink(action: ResultLinkAction): Promise<void> {
    if (!job.result) return;
    cardMessage = '';
    moreOpen = false;
    try {
      const reply = await invokeResultLinkAction(`${job.id}-${Date.now()}`, action.key, job.result.outputs, job.toolId, null);
      cardMessage = reply.message || `Sent to ${action.app}`;
    } catch (error) {
      cardMessage = plainError(String(error));
    }
  }

  async function copy(): Promise<void> {
    cardMessage = '';
    try {
      await copyImageResult(outputs[0]);
      cardMessage = 'Copied';
    } catch (error) {
      cardMessage = plainError(String(error));
    }
  }

  // The card's keys work while the card itself has focus (its buttons keep their own keys).
  function cardKey(event: KeyboardEvent): void {
    if (!resultCard || event.target !== event.currentTarget) return;
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'c' && copyable) {
      event.preventDefault();
      void copy();
      return;
    }
    if (event.ctrlKey || event.metaKey || event.altKey) return;
    const hit = cardActions.find((c) => c.keys.includes(event.key.toLowerCase()));
    if (hit) {
      event.preventDefault();
      void runLink(hit.action);
    }
  }

  function retry(): void {
    if (onRetry) return onRetry();
    if (tool) void openToolInIsland(tool.id).catch((error) => { box.jobError = String(error); });
  }
</script>

{#snippet body()}
  <div class="job-card-head">
    <span class="glyph-tile sm"><Icon name={tool ? box.iconForCategory(tool.category) : 'sparkle'} size={14} /></span>
    <div class="job-card-title">
      <strong title={title}>{title}</strong>
      {#if detail?.title && tool}<span>{tool.name}</span>{/if}
    </div>
    <span class="badge {tone}">{box.jobStatusText(job.status)}</span>
  </div>

  {#if steps.length > 1}
    <ol class="job-steps" aria-label="Steps">
      {#each steps as step, index (index)}
        {@const done = (detail?.step ?? 0) > index || job.status === 'succeeded'}
        {@const current = active && (detail?.step ?? 0) === index}
        <li class:step-done={done} class:step-current={current} aria-current={current ? 'step' : undefined}>
          {#if done}<Icon name="check" size={11} />{/if}<span>{step}</span>
        </li>
      {/each}
    </ol>
  {/if}

  {#if active}
    <div class="job-progress-track" class:indeterminate={percent === null} role="progressbar" aria-label="{title} progress" aria-valuemin="0" aria-valuemax="100" aria-valuenow={percent ?? undefined} aria-valuetext={percent === null ? 'Working' : `${percent} percent`}>
      <span style={percent === null ? undefined : `width:${percent}%`}></span>
    </div>
    <div class="job-card-numbers">
      <span>{stats || note}</span>
      {#if percent !== null}<span class="job-percent">{percent}%</span>{/if}
    </div>
  {:else}
    <p class="job-card-note" role={failed ? 'alert' : undefined}>{note}</p>
  {/if}

  <div class="job-card-actions">
    {#if active}
      <button type="button" class="btn sm" disabled={box.cancellingJobId === job.id || job.status === 'cancelling'} onclick={() => void box.cancelBackgroundJob(job)}><Icon name="close" size={13} /><span>{box.cancellingJobId === job.id || job.status === 'cancelling' ? 'Cancelling…' : 'Cancel'}</span></button>
    {:else}
      {#if outputs.length === 1}
        <button type="button" class="btn sm" onclick={() => void box.showArtifact(outputs[0], false)}><Icon name="external" size={13} /><span>Open</span></button>
        {#if copyable}<button type="button" class="btn sm ghost" title="Copy (Ctrl+C)" onclick={() => void copy()}><Icon name="copy" size={13} /><span>Copy</span></button>{/if}
        {#each cardActions as c (c.key)}
          <button type="button" class="btn sm ghost" title="{c.label} ({c.hint})" onclick={() => void runLink(c.action)}><Icon name={c.icon} size={13} /><span>{c.label}</span></button>
        {/each}
        <button type="button" class="btn sm ghost" onclick={() => void box.showArtifact(outputs[0], true)}><Icon name="showInFolder" size={13} /><span>Show in folder</span></button>
        {#if moreActions.length}
          <button type="button" class="btn sm ghost" aria-label="More actions" aria-expanded={moreOpen} onclick={() => (moreOpen = !moreOpen)}><Icon name="more" size={13} /></button>
        {/if}
      {/if}
      {#if job.result && tool && outputs.length !== 1}
        <button type="button" class="btn sm" onclick={() => box.viewJobResult(job)}><Icon name="external" size={13} /><span>{outputs.length > 1 ? `Open ${outputs.length} results` : 'Open result'}</span></button>
      {/if}
      {#if (failed || job.status === 'cancelled') && tool}
        <button type="button" class="btn sm ghost" onclick={retry}><Icon name="refresh" size={13} /><span>Try again</span></button>
      {/if}
    {/if}
  </div>
  {#if moreOpen && moreActions.length}
    <div class="job-card-more" role="group" aria-label="More actions">
      {#each moreActions as action (action.key)}
        <button type="button" class="btn sm ghost" onclick={() => void runLink(action)}><span>{action.title}</span></button>
      {/each}
    </div>
  {/if}
  {#if cardMessage}<p class="job-card-note" role="status">{cardMessage}</p>{/if}
{/snippet}

{#if !active && outputs.length === 1}
  <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions (the result card takes its keys while focused: P, S, Space, Ctrl+C) -->
  <article class="job-card" class:result-card={resultCard} class:job-failed={failed} aria-label={resultCard ? `Result: ${title}` : `${title}: ${box.jobStatusText(job.status)}`} tabindex={resultCard ? 0 : undefined} onkeydown={cardKey} use:draggableArtifact={outputs[0]}>{@render body()}</article>
{:else}
  <article class="job-card" class:job-active={active} class:job-failed={failed} aria-label="{title}: {box.jobStatusText(job.status)}">{@render body()}</article>
{/if}
