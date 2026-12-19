<script lang="ts">
  import {
    createFolder,
    deleteEntry,
    downloadUrl,
    listFiles,
    renameEntry,
    uploadFile,
  } from '../lib/api';
  import {
    formatBytes,
    formatDate,
    isPreviewableImage,
    isPreviewablePdf,
    isPreviewableText,
  } from '../lib/format';
  import type { FileEntry } from '../lib/types';

  let {
    initialPath,
    daemonRunning,
    onNotice,
    onError,
    onRefreshState,
  }: {
    initialPath: string;
    daemonRunning: boolean;
    onNotice: (message: string) => void;
    onError: (message: string) => void;
    onRefreshState: () => Promise<void>;
  } = $props();

  let currentPath = $state('');
  let entries = $state<FileEntry[]>([]);
  let writable = $state(true);
  let loading = $state(false);
  let uploading = $state(false);
  let search = $state('');
  let newFolderName = $state('');
  let showNewFolder = $state(false);
  let dragging = $state(false);
  let previewEntry = $state<FileEntry | null>(null);
  let previewText = $state('');
  let fileInput = $state<HTMLInputElement | undefined>(undefined);

  let breadcrumbs = $derived(currentPath ? currentPath.split('/').filter(Boolean) : []);
  let filteredEntries = $derived(
    search.trim()
      ? entries.filter((item) =>
          item.display_name.toLowerCase().includes(search.trim().toLowerCase()),
        )
      : entries,
  );

  async function loadDir(path = currentPath) {
    loading = true;
    try {
      const res = await listFiles(path);
      currentPath = path;
      entries = res.entries ?? [];
      writable = res.writable ?? true;
    } catch (err) {
      onError(err instanceof Error ? err.message : 'Failed to list files');
    } finally {
      loading = false;
    }
  }

  $effect(() => {
    void loadDir(initialPath);
  });

  async function handleUploadFiles(files: FileList | File[]) {
    const list = Array.from(files);
    if (!list.length) return;
    uploading = true;
    try {
      for (const file of list) {
        await uploadFile(currentPath, file);
      }
      onNotice(list.length === 1 ? `Uploaded ${list[0].name}.` : `Uploaded ${list.length} files.`);
      await loadDir(currentPath);
      await onRefreshState();
    } catch (err) {
      onError(err instanceof Error ? err.message : 'Upload failed');
    } finally {
      uploading = false;
      if (fileInput) fileInput.value = '';
    }
  }

  async function handleCreateFolder() {
    const name = newFolderName.trim();
    if (!name) return;
    try {
      await createFolder(currentPath, name);
      newFolderName = '';
      showNewFolder = false;
      onNotice(`Created folder "${name}".`);
      await loadDir(currentPath);
      await onRefreshState();
    } catch (err) {
      onError(err instanceof Error ? err.message : 'Could not create folder');
    }
  }

  async function handleRename(entry: FileEntry) {
    const nextName = window.prompt('Rename to:', entry.display_name)?.trim();
    if (!nextName || nextName === entry.display_name) return;
    const parent = entry.parent_path ? `${entry.parent_path}/` : '';
    try {
      await renameEntry(entry.path, `${parent}${nextName}`);
      onNotice(`Renamed to "${nextName}".`);
      await loadDir(currentPath);
    } catch (err) {
      onError(err instanceof Error ? err.message : 'Rename failed');
    }
  }

  async function handleDelete(entry: FileEntry) {
    if (!window.confirm(`Delete "${entry.display_name}"?`)) return;
    try {
      await deleteEntry(entry.path);
      onNotice(`Deleted "${entry.display_name}".`);
      await loadDir(currentPath);
      await onRefreshState();
    } catch (err) {
      onError(err instanceof Error ? err.message : 'Delete failed');
    }
  }

  async function openEntry(entry: FileEntry) {
    if (entry.kind === 'directory') {
      search = '';
      await loadDir(entry.path);
      return;
    }
    if (isPreviewableImage(entry.display_name) || isPreviewablePdf(entry.display_name)) {
      previewText = '';
      previewEntry = entry;
      return;
    }
    if (isPreviewableText(entry.display_name) && entry.size <= 512 * 1024) {
      previewEntry = entry;
      previewText = 'Loading…';
      try {
        const res = await fetch(downloadUrl(entry.path, true));
        previewText = await res.text();
      } catch {
        previewText = 'Could not load preview.';
      }
      return;
    }
    window.open(downloadUrl(entry.path, false), '_blank', 'noopener');
  }

  function handleDrop(event: DragEvent) {
    event.preventDefault();
    dragging = false;
    if (!writable || !daemonRunning) return;
    if (event.dataTransfer?.files?.length) {
      void handleUploadFiles(event.dataTransfer.files);
    }
  }
</script>

<div
  class="card"
  class:drop-active={dragging}
  role="region"
  aria-label="Files"
  ondragover={(e) => {
    e.preventDefault();
    dragging = true;
  }}
  ondragleave={() => (dragging = false)}
  ondrop={handleDrop}
>
  <div class="card-header">
    <div class="breadcrumbs">
      <button class="crumb" onclick={() => loadDir('')}>My Drive</button>
      {#each breadcrumbs as part, index}
        <span class="muted">/</span>
        <button
          class="crumb"
          onclick={() => loadDir(breadcrumbs.slice(0, index + 1).join('/'))}
        >
          {part}
        </button>
      {/each}
    </div>

    <div class="row">
      <input
        class="input search"
        bind:value={search}
        placeholder="Filter folder…"
        aria-label="Filter folder"
      />
      {#if writable}
        <button
          class="btn"
          disabled={!daemonRunning || uploading}
          onclick={() => (showNewFolder = !showNewFolder)}
        >
          New folder
        </button>
        <button
          class="btn primary"
          disabled={!daemonRunning || uploading}
          onclick={() => fileInput?.click()}
        >
          {uploading ? 'Uploading…' : 'Upload'}
        </button>
        <input
          bind:this={fileInput}
          type="file"
          multiple
          hidden
          onchange={(e) => {
            const target = e.currentTarget as HTMLInputElement;
            if (target.files) void handleUploadFiles(target.files);
          }}
        />
      {/if}
      <button class="btn" disabled={loading} onclick={() => loadDir(currentPath)}>
        Refresh
      </button>
    </div>
  </div>

  {#if !daemonRunning}
    <p class="muted" style="margin-top: 0;">
      Sync is paused. You can browse and download files; resume sync in Settings to upload or edit.
    </p>
  {/if}

  {#if showNewFolder}
    <div class="row" style="margin-bottom: 14px;">
      <input
        class="input"
        style="max-width: 300px;"
        bind:value={newFolderName}
        placeholder="Folder name"
        onkeydown={(e) => e.key === 'Enter' && handleCreateFolder()}
      />
      <button class="btn primary" disabled={!newFolderName.trim()} onclick={handleCreateFolder}>
        Create
      </button>
      <button class="btn" onclick={() => (showNewFolder = false)}>Cancel</button>
    </div>
  {/if}

  {#if loading && !entries.length}
    <p class="muted">Loading files…</p>
  {:else if !filteredEntries.length}
    <div class="empty">
      <p class="muted" style="margin: 0;">
        {search.trim() ? 'No matching files in this folder.' : 'This folder is empty. Drop files here or click Upload.'}
      </p>
    </div>
  {:else}
    <div class="stack">
      {#each filteredEntries as entry (entry.path)}
        <div class="list-item file-row">
          <button class="file-main" onclick={() => openEntry(entry)}>
            <span class="icon" aria-hidden="true">
              {#if entry.kind === 'directory'}
                <svg viewBox="0 0 24 24" width="20" height="20" fill="#7c6cff">
                  <path d="M10 4H4a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-8l-2-2z" />
                </svg>
              {:else}
                <svg viewBox="0 0 24 24" width="20" height="20" fill="#97a0b5">
                  <path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8l-6-6zm1 7V3.5L19.5 9H15z" />
                </svg>
              {/if}
            </span>
            <span class="file-meta">
              <span class="file-name">{entry.display_name}</span>
              <span class="muted">
                {entry.kind === 'directory' ? 'Folder' : formatBytes(entry.size)}
                {#if entry.modified_at}
                  · {formatDate(entry.modified_at)}
                {/if}
              </span>
            </span>
          </button>

          <div class="row">
            {#if entry.kind === 'file'}
              <a class="btn sm" href={downloadUrl(entry.path, false)} download={entry.display_name}>
                Download
              </a>
            {/if}
            {#if writable && daemonRunning}
              <button class="btn sm" onclick={() => handleRename(entry)}>Rename</button>
              <button class="btn sm danger" onclick={() => handleDelete(entry)}>Delete</button>
            {/if}
          </div>
        </div>
      {/each}
    </div>
  {/if}
</div>

{#if previewEntry}
  <div class="modal-backdrop" role="presentation" onclick={() => (previewEntry = null)}>
    <div class="modal" role="dialog" aria-label={previewEntry.display_name} tabindex="-1" onclick={(e) => e.stopPropagation()} onkeydown={(e) => e.key === 'Escape' && (previewEntry = null)}>
      <div class="card-header">
        <h2>{previewEntry.display_name}</h2>
        <div class="row">
          <a class="btn sm primary" href={downloadUrl(previewEntry.path, false)} download={previewEntry.display_name}>
            Download
          </a>
          <button class="btn sm" onclick={() => (previewEntry = null)}>Close</button>
        </div>
      </div>

      {#if isPreviewableImage(previewEntry.display_name)}
        <img
          src={downloadUrl(previewEntry.path, true)}
          alt={previewEntry.display_name}
          style="max-width: 100%; max-height: 70vh; border-radius: 8px; display: block; margin: 0 auto;"
        />
      {:else if isPreviewablePdf(previewEntry.display_name)}
        <iframe
          title={previewEntry.display_name}
          src={downloadUrl(previewEntry.path, true)}
          style="width: 100%; height: 70vh; border: 0; border-radius: 8px; background: #fff;"
        ></iframe>
      {:else}
        <pre class="mono preview-text">{previewText}</pre>
      {/if}
    </div>
  </div>
{/if}

<style>
  .drop-active {
    border-color: var(--accent);
    box-shadow: 0 0 0 2px var(--accent-soft);
  }

  .breadcrumbs {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }

  .crumb {
    border: none;
    background: transparent;
    padding: 4px 6px;
    border-radius: 6px;
    font-weight: 600;
    color: var(--text);
  }

  .crumb:hover {
    background: var(--surface-2);
  }

  .search {
    width: 180px;
    padding: 7px 10px;
  }

  .file-row {
    padding: 9px 12px;
  }

  .file-main {
    display: flex;
    align-items: center;
    gap: 11px;
    border: none;
    background: transparent;
    text-align: left;
    flex: 1;
    min-width: 200px;
    padding: 0;
  }

  .file-meta {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .file-name {
    font-weight: 550;
    word-break: break-word;
  }

  .empty {
    border: 1px dashed var(--border-strong);
    border-radius: var(--radius-sm);
    padding: 36px 16px;
    text-align: center;
  }

  .preview-text {
    background: var(--bg);
    padding: 14px;
    border-radius: 8px;
    max-height: 68vh;
    overflow: auto;
    white-space: pre-wrap;
    margin: 0;
  }

  a.btn {
    text-decoration: none;
  }
</style>
