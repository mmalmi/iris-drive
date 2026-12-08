import type {
  FileListResponse,
  QrMatrixResponse,
  RecoverySecretExport,
  ShareSearchResponse,
  StateEnvelope,
} from './types';

async function requestJson<T>(url: string, init?: RequestInit): Promise<T> {
  const response = await fetch(url, init);
  const text = await response.text();
  let parsed: unknown = null;
  if (text.trim()) {
    try {
      parsed = JSON.parse(text);
    } catch {
      if (!response.ok) {
        throw new Error(text.trim() || `Request failed (${response.status})`);
      }
      throw new Error('Unexpected response from server');
    }
  }
  if (!response.ok) {
    const message =
      parsed && typeof parsed === 'object' && 'error' in parsed && typeof parsed.error === 'string'
        ? parsed.error
        : `Request failed (${response.status})`;
    throw new Error(message);
  }
  return parsed as T;
}

export function fetchState(refresh = false): Promise<StateEnvelope> {
  return requestJson<StateEnvelope>(`./api/state${refresh ? '?refresh=true' : ''}`);
}

export function dispatchAction(action: Record<string, unknown>): Promise<StateEnvelope> {
  return requestJson<StateEnvelope>('./api/action', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(action),
  });
}

export function fetchQrMatrix(value: string): Promise<QrMatrixResponse> {
  return requestJson<QrMatrixResponse>('./api/qr_matrix', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ value }),
  });
}

export function fetchRecoverySecret(): Promise<RecoverySecretExport> {
  return requestJson<RecoverySecretExport>('./api/recovery-secret', {
    method: 'POST',
  });
}

export function searchSharePeople(query: string, limit = 8): Promise<ShareSearchResponse> {
  const params = new URLSearchParams({ q: query, limit: String(limit) });
  return requestJson<ShareSearchResponse>(`./api/share-people/search?${params.toString()}`);
}

export function listFiles(path: string): Promise<FileListResponse> {
  const params = new URLSearchParams();
  if (path) params.set('path', path);
  const query = params.toString();
  return requestJson<FileListResponse>(`./api/files${query ? `?${query}` : ''}`);
}

export function downloadUrl(path: string, inline = false): string {
  const params = new URLSearchParams({ path });
  if (inline) params.set('inline', 'true');
  return `./api/files/download?${params.toString()}`;
}

export function uploadFile(parent: string, file: File): Promise<Record<string, unknown>> {
  const params = new URLSearchParams({ parent, name: file.name });
  return requestJson<Record<string, unknown>>(`./api/files/upload?${params.toString()}`, {
    method: 'POST',
    headers: { 'Content-Type': file.type || 'application/octet-stream' },
    body: file,
  });
}

export function createFolder(parent: string, name: string): Promise<Record<string, unknown>> {
  return requestJson<Record<string, unknown>>('./api/files/mkdir', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ parent, name }),
  });
}

export function renameEntry(oldPath: string, newPath: string): Promise<Record<string, unknown>> {
  return requestJson<Record<string, unknown>>('./api/files/rename', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ old_path: oldPath, new_path: newPath }),
  });
}

export function deleteEntry(path: string): Promise<Record<string, unknown>> {
  return requestJson<Record<string, unknown>>('./api/files/delete', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ path }),
  });
}
