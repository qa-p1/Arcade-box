<script lang="ts">
  // One card for a job, the same in the Island and on the Jobs page: what it works on, its steps with the current
  // one marked, a bar that only moves forward, the numbers (size, speed, time left), and what to do next.
  import Icon from './Icon.svelte';
  import { draggableArtifact, openToolInIsland } from './arcade';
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
        <button type="button" class="btn sm ghost" onclick={() => void box.showArtifact(outputs[0], true)}><Icon name="showInFolder" size={13} /><span>Show in folder</span></button>
      {/if}
      {#if job.result && tool && outputs.length !== 1}
        <button type="button" class="btn sm" onclick={() => box.viewJobResult(job)}><Icon name="external" size={13} /><span>{outputs.length > 1 ? `Open ${outputs.length} results` : 'Open result'}</span></button>
      {/if}
      {#if (failed || job.status === 'cancelled') && tool}
        <button type="button" class="btn sm ghost" onclick={retry}><Icon name="refresh" size={13} /><span>Try again</span></button>
      {/if}
    {/if}
  </div>
{/snippet}

{#if !active && outputs.length === 1}
  <article class="job-card" class:job-failed={failed} aria-label="{title}: {box.jobStatusText(job.status)}" use:draggableArtifact={outputs[0]}>{@render body()}</article>
{:else}
  <article class="job-card" class:job-active={active} class:job-failed={failed} aria-label="{title}: {box.jobStatusText(job.status)}">{@render body()}</article>
{/if}
