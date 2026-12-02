<script lang="ts">
  import Icon from '../lib/Icon.svelte';
  import JobCard from '../lib/JobCard.svelte';
  import { useBox } from '../box.svelte';

  const box = useBox();
  const running = $derived(box.backgroundJobs.filter(box.jobIsActive));
  const finished = $derived(box.backgroundJobs.filter((job) => !box.jobIsActive(job)));
</script>

<header class="page-head">
  <div>
    <h1>Jobs</h1>
    <p class="sub">Long tasks keep running while the Island is closed.</p>
  </div>
</header>

{#if box.jobError}<div class="notice danger" role="alert"><Icon name="alert" /><span class="row-main">Couldn't update the job. {box.jobError}</span></div>{/if}

{#if box.backgroundJobs.length === 0}
  <div class="empty-state"><Icon name="clock" size={24} /><h2>No jobs yet</h2><p>Downloads, video conversions and other long tasks show here while they run, and stay here when they finish.</p></div>
{:else}
  {#if running.length}
    <section class="job-section" aria-labelledby="jobs-running"><h2 id="jobs-running">Running</h2><div class="job-list">{#each running as job (job.id)}<JobCard {job} />{/each}</div></section>
  {/if}
  {#if finished.length}
    <section class="job-section" aria-labelledby="jobs-finished"><h2 id="jobs-finished">Finished</h2><div class="job-list">{#each finished as job (job.id)}<JobCard {job} />{/each}</div></section>
  {/if}
{/if}
