<script lang="ts">
  // The one way to set a global shortcut (STANDARD §5.1), as in Arcade Tools:
  // shows the current keys, records a new chord on click or Enter (through
  // Link's hook on Windows, so Win combinations and Print can be picked),
  // checks it with Link 1.4 (other Arcade apps, system shortcuts, held chords)
  // and applies it at once. A clash asks first; Esc cancels; Backspace clears
  // where allowed.
  import { onDestroy } from 'svelte';
  import Icon from './Icon.svelte';
  import { checkShortcutConflict, releaseShortcutOwner, startShortcutRecording, type ShortcutConflictInfo } from './arcade';
  import { chordFromEvent, chordParts, isPlainKey, needsModifier, normalizeChord } from './chords';

  type Props = {
    value: string;
    label: string;
    defaultValue?: string;
    allowEmpty?: boolean;
    disabled?: boolean;
    conflictsFor?: (chord: string) => Promise<string[]>;
    onApply: (chord: string) => Promise<void>;
  };
  let { value, label, defaultValue, allowEmpty = false, disabled = false, conflictsFor = async () => [], onApply }: Props = $props();

  type Pending = { chord: string; message: string; canOverwrite: boolean; overwriteLabel: string; ownerApp?: string; ownerShortcut?: string };

  let recording = $state(false);
  let hooked = $state(false);
  let heldMods = $state('');
  let busy = $state(false);
  let pending = $state<Pending | null>(null);
  let hint = $state('');
  let error = $state('');
  let button: HTMLButtonElement;
  let stopHook: () => void = () => {};
  let session = 0;

  function stopRecording(): void {
    session += 1;
    stopHook();
    stopHook = () => {};
    hooked = false;
    heldMods = '';
    recording = false;
  }

  onDestroy(stopRecording);

  function start(): void {
    if (disabled || busy) return;
    stopRecording();
    recording = true;
    pending = null;
    hint = '';
    error = '';
    const mine = ++session;
    void startShortcutRecording((event) => {
      if (mine !== session) return;
      if (event.kind === 'held') {
        heldMods = event.value ?? '';
      } else if (event.kind === 'invalid') {
        heldMods = '';
        hint = event.value ?? "That key can't be a shortcut. Choose another.";
      } else if (event.kind === 'cancel') {
        stopRecording();
        hint = '';
      } else if (event.kind === 'clear') {
        stopRecording();
        hint = '';
        if (allowEmpty) void apply('');
      } else if (event.kind === 'chord' && event.value) {
        stopRecording();
        hint = '';
        void review(event.value);
      }
    }).then((hook) => {
      if (mine !== session) {
        hook.stop();
        return;
      }
      hooked = hook.hooked;
      stopHook = hook.stop;
    }).catch(() => undefined);
  }

  async function apply(chord: string): Promise<void> {
    busy = true;
    error = '';
    try {
      await onApply(chord);
    } catch (failure) {
      error = `Couldn't set this shortcut. ${message(failure)}`;
    } finally {
      busy = false;
    }
  }

  function message(failure: unknown): string {
    return typeof failure === 'string' ? failure : (failure as { message?: string }).message ?? String(failure);
  }

  async function review(chord: string): Promise<void> {
    if (normalizeChord(chord) === normalizeChord(value)) return;
    let conflict: ShortcutConflictInfo | null = null;
    let checked = false;
    try {
      conflict = await checkShortcutConflict(chord);
      checked = true;
    } catch {
      checked = false;
    }
    if (conflict) {
      pending = {
        chord,
        message: conflict.message,
        canOverwrite: conflict.canOverwrite,
        overwriteLabel: conflict.overwriteLabel,
        ownerApp: conflict.ownerApp ?? undefined,
        ownerShortcut: conflict.ownerShortcut ?? undefined,
      };
      return;
    }
    // Without Link's check (a page outside the app), the caller's own list.
    const owners = checked ? [] : await conflictsFor(chord).catch(() => []);
    if (owners.length) {
      pending = { chord, message: `${chordParts(chord).join(' ')} is used by ${owners.join(', ')}.`, canOverwrite: true, overwriteLabel: 'Use anyway' };
      return;
    }
    await apply(chord);
  }

  function key(event: KeyboardEvent): void {
    if (!recording || hooked) return;
    if (event.key === 'Tab') { stopRecording(); return; }
    event.preventDefault();
    event.stopPropagation();
    const plain = isPlainKey(event);
    if (event.key === 'Escape' && plain) { stopRecording(); hint = ''; return; }
    if ((event.key === 'Backspace' || event.key === 'Delete') && plain && allowEmpty) {
      stopRecording();
      hint = '';
      void apply('');
      return;
    }
    const chord = chordFromEvent(event);
    if (!chord) return;
    if (needsModifier(chord)) {
      hint = 'Add Ctrl, Alt or Super: on its own, this key would stop working everywhere else.';
      return;
    }
    stopRecording();
    hint = '';
    void review(chord);
  }

  async function overwrite(): Promise<void> {
    const current = pending;
    pending = null;
    if (!current) return;
    if (current.ownerApp && current.ownerShortcut) {
      busy = true;
      try {
        await releaseShortcutOwner(current.ownerApp, current.ownerShortcut);
      } catch (failure) {
        error = message(failure);
        busy = false;
        return;
      }
      busy = false;
    }
    await apply(current.chord);
  }

  function chooseAnother(): void {
    pending = null;
    start();
    button?.focus();
  }
</script>

<div class="recorder">
  <button
    bind:this={button}
    type="button"
    class="shortcut-recorder"
    class:recording
    class:busy
    {disabled}
    onclick={start}
    onkeydown={key}
    onblur={stopRecording}
  >
    <!-- The name is the visible text with the label before it and the instruction after (WCAG 2.5.3). -->
    <span class="visually-hidden">{label}: </span>
    {#if recording}
      {#if heldMods}
        <span class="key-chip-list">{#each chordParts(heldMods) as part, i (`held-${part}-${i}`)}{#if i > 0}{' '}{/if}<kbd class="key-chip">{part}</kbd>{/each} + …</span>
      {:else}
        Press keys…
      {/if}<span class="visually-hidden"> Escape cancels.{allowEmpty ? ' Backspace clears.' : ''}</span>
    {:else if value}
      <span class="key-chip-list">{#each chordParts(value) as part, i (`${part}-${i}`)}{#if i > 0}{' '}{/if}<kbd class="key-chip">{part}</kbd>{/each}</span><span class="visually-hidden">. Press Enter to change.</span>
    {:else}
      <span class="muted">No shortcut</span><span class="visually-hidden">. Press Enter to change.</span>
    {/if}
  </button>
  {#if defaultValue !== undefined && normalizeChord(value) !== normalizeChord(defaultValue)}
    <button type="button" class="btn ghost sm" disabled={disabled || busy} onclick={() => void apply(defaultValue)}>Reset to default</button>
  {/if}
</div>
{#if pending}
  <div class="notice warn recorder-notice" role="alert">
    <Icon name="alert" />
    <span class="row-main">{pending.message}</span>
    {#if pending.canOverwrite}
      <button type="button" class="btn sm" onclick={() => void overwrite()}>{pending.overwriteLabel}</button>
    {/if}
    <button type="button" class="btn sm ghost" onclick={chooseAnother}>Choose another</button>
  </div>
{/if}
{#if hint}<p class="status-warning recorder-hint" role="alert">{hint}</p>{/if}
{#if error}<p class="error-text" role="alert">{error}</p>{/if}

<style>
  .recorder { display: inline-flex; flex-wrap: wrap; align-items: center; gap: var(--sp-6); }
  .recorder-notice, .recorder-hint { width: 100%; margin-top: var(--sp-8); }
</style>
