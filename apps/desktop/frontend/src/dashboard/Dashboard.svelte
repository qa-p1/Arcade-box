<script lang="ts">
  import Sidebar from './Sidebar.svelte';
  import ToolsPage from './ToolsPage.svelte';
  import JobsPage from './JobsPage.svelte';
  import PipelinesPage from './PipelinesPage.svelte';
  import PluginsPage from './PluginsPage.svelte';
  import EnginesPage from './EnginesPage.svelte';
  import SettingsPage from './SettingsPage.svelte';
  import Icon from '../lib/Icon.svelte';
  import { useBox } from '../box.svelte';
  import { systemMaterial } from '../lib/arcade';
  import { onMount } from 'svelte';

  const box = useBox();
  let content: HTMLElement;

  // Windows 11 Mica: the window was created with it, so the sidebar lets it show through.
  let material = $state(false);
  onMount(() => { void systemMaterial().then((state) => { material = state.active; }).catch(() => {}); });

  $effect(() => {
    // Each page/category starts at its heading, independently of the sidebar.
    if (box.catalogMode && box.categoryFilter) content?.scrollTo(0, 0);
  });
</script>

<div class="app-shell dashboard-shell" class:system-material={material}>
  <Sidebar />
  <!-- svelte-ignore a11y_no_noninteractive_tabindex (the scrollable landmark needs keyboard focus for PageDown/Home/End) -->
  <main class="shell-main" bind:this={content} tabindex="0" aria-label="Dashboard content">
    <div class="page-main">
      {#if box.whatsNewVisible}
        <section class="notice-card whats-new" aria-labelledby="whats-new-title">
          <span class="notice-icon"><Icon name="sparkle" size={16} /></span>
          <div>
            <strong id="whats-new-title">What's new in Arcade Box {box.whatsNew.minor}</strong>
            <ul>{#each box.whatsNew.points as point (point)}<li>{point}</li>{/each}</ul>
            <button type="button" class="btn sm" onclick={() => void box.dismissWhatsNew()}>Got it</button>
          </div>
        </section>
      {/if}
      {#if box.catalogMode === 'jobs'}<JobsPage />
      {:else if box.catalogMode === 'pipelines'}<PipelinesPage />
      {:else if box.catalogMode === 'plugins'}<PluginsPage />
      {:else if box.catalogMode === 'engines'}<EnginesPage />
      {:else if box.catalogMode === 'settings'}<SettingsPage />
      {:else}<ToolsPage />{/if}
    </div>
  </main>
</div>
