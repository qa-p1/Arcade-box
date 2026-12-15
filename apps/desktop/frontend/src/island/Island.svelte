<script lang="ts">
  import IslandTool from './IslandTool.svelte';
  import IslandSearch from './IslandSearch.svelte';
  import IslandFooter from './IslandFooter.svelte';
  import Onboarding from './Onboarding.svelte';
  import { useBox } from '../box.svelte';

  const box = useBox();
</script>
<section bind:this={box.islandShell} class:expanded={!box.isCompact} class:compact={box.isCompact} class:tool-open={Boolean(box.selectedTool)} class:typing={!box.selectedTool && box.query.trim().length > 0} class:dismissing={box.dismissing} style:height={box.islandHeight ? `${box.islandHeight}px` : undefined} class="island-shell" aria-label="Arcade Box action surface">
  <div class="island-content" bind:this={box.islandContent}>
  {#if box.onboardingReady && box.onboardingVisible}
    <Onboarding />
  {:else if box.selectedTool}
    <IslandTool />
  {:else}
    <IslandSearch />
  {/if}

  <IslandFooter />
  </div>
  {#if box.dragOver}
    <div class="drop-overlay" aria-hidden="true"><span>{box.selectedTool ? `Drop to add to ${box.selectedTool.name}` : 'Drop a file to see what Box can do with it'}</span></div>
  {/if}
</section>
