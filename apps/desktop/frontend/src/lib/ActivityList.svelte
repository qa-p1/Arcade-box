<script lang="ts">
  // What Arcade Box changed in your files: each file a flow moved or renamed, with Undo. Ctrl+Z (⌘Z) undoes the
  // newest change that can still be undone, as long as you aren't typing in a field.
  import { onMount } from 'svelte';
  import Icon from './Icon.svelte';
  import { clearActivity, listActivity, undoActivity, type ActivityEntry } from './arcade';
  import { plainError } from './plain-errors';

  let entries = $state<ActivityEntry[]>([]);
  let message = $state('');
  let error = $state('');
  let busy = $state(0);

  const fileName = (path: string) => path.split(/[\\/]/).pop() || path;
  const folder = (path: string) => path.slice(0, Math.max(path.lastIndexOf('/'), path.lastIndexOf('\\'))) || path;

  async function refresh(): Promise<void> {
    entries = await listActivity().catch(() => entries);
  }

  async function undo(entry: ActivityEntry): Promise<void> {
    busy = entry.id;
    error = '';
    message = '';
    try {
      await undoActivity(entry.id);
      message = `${fileName(entry.destination)} is back as ${fileName(entry.source)} in ${folder(entry.source)}.`;
      await refresh();
    } catch (problem) {
      error = plainError(String(problem));
    } finally {
      busy = 0;
    }
  }

  async function clear(): Promise<void> {
    await clearActivity().catch(() => {});
    message = '';
    await refresh();
  }

  function onKeydown(event: KeyboardEvent): void {
    if (!(event.ctrlKey || event.metaKey) || event.shiftKey || event.key.toLowerCase() !== 'z' || event.defaultPrevented) return;
    const target = event.target as HTMLElement | null;
    if (target && (target.isContentEditable || ['INPUT', 'TEXTAREA', 'SELECT'].includes(target.tagName))) return;
    const latest = entries.find((entry) => !entry.undone);
    if (!latest) return;
    event.preventDefault();
    void undo(latest);
  }

  onMount(() => {
    void refresh();
    const again = () => void refresh();
    window.addEventListener('focus', again);
    return () => window.removeEventListener('focus', again);
  });
</script>

<svelte:window onkeydown={onKeydown} />

<section class="catalog-section activity" aria-labelledby="activity-heading">
  <div class="catalog-section-heading">
    <div><h2 id="activity-heading">Changes to your files</h2><span>Files your flows moved or renamed. Undo puts one back.</span></div>
    {#if entries.length}<button type="button" class="quiet-button" onclick={() => void clear()}>Clear list</button>{/if}
  </div>
  {#if message}<p class="pipeline-message" role="status">{message}</p>{/if}
  {#if error}<p class="field-error" role="alert">{error}</p>{/if}
  {#if entries.length}
    <ul class="activity-list">
      {#each entries as entry (entry.id)}
        <li class:undone={entry.undone}>
          <Icon name={entry.kind === 'move' ? 'folder' : 'edit'} size={14} />
          <span class="activity-copy">
            <strong title={entry.destination}>{entry.kind === 'move' ? `Moved ${fileName(entry.source)}` : `Renamed ${fileName(entry.source)} to ${fileName(entry.destination)}`}</strong>
            <small title={entry.kind === 'move' ? entry.destination : entry.source}>{entry.kind === 'move' ? `to ${folder(entry.destination)}` : `in ${folder(entry.source)}`} · {entry.createdAt.replace('T', ' ').slice(0, 16)} UTC</small>
          </span>
          {#if entry.undone}<span class="badge">Undone</span>
          {:else}<button type="button" class="quiet-button" disabled={busy !== 0} onclick={() => void undo(entry)}><Icon name="refresh" size={13} /><span>{busy === entry.id ? 'Undoing…' : 'Undo'}</span></button>{/if}
        </li>
      {/each}
    </ul>
  {:else}
    <p class="activity-empty">Nothing yet. When a flow moves or renames a file, it shows here so you can put it back.</p>
  {/if}
</section>

<style>
  .activity-list { display: grid; gap: 6px; margin: 0; padding: 0; list-style: none; }
  .activity-list li { display: flex; align-items: center; gap: 10px; min-width: 0; padding: 8px 10px; border: 1px solid var(--line); border-radius: 10px; background: var(--panel); }
  .activity-list li.undone { opacity: .6; }
  .activity-copy { display: grid; flex: 1 1 auto; gap: 2px; min-width: 0; }
  .activity-copy strong, .activity-copy small { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .activity-copy small { color: var(--muted); font-size: var(--fs-small); }
  .activity-empty { margin: 0; color: var(--muted); font-size: var(--fs-small); }
</style>
