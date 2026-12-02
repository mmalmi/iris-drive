export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B';
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  let value = bytes;
  let unit = 0;
  while (value >= 1000 && unit + 1 < units.length) {
    value /= 1000;
    unit += 1;
  }
  return unit === 0 ? `${Math.round(value)} B` : `${value.toFixed(1)} ${units[unit]}`;
}

export function formatDate(unixSeconds?: number): string {
  if (!unixSeconds || unixSeconds <= 0) return '—';
  const ms = unixSeconds > 1_000_000_000_000 ? unixSeconds : unixSeconds * 1000;
  return new Date(ms).toLocaleDateString(undefined, {
    year: 'numeric',
    month: 'short',
    day: 'numeric',
  });
}

export function shortKey(key: string): string {
  if (!key || key.length <= 20) return key;
  return `${key.slice(0, 12)}…${key.slice(-8)}`;
}

/**
 * Copies text even over plain HTTP (e.g. http://umbrel.local:38190) where
 * navigator.clipboard is unavailable outside a secure context.
 */
export async function copyText(text: string): Promise<boolean> {
  if (!text) return false;
  if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      // Fall through to legacy selection copy for plain HTTP contexts.
    }
  }
  const textarea = document.createElement('textarea');
  textarea.value = text;
  textarea.setAttribute('readonly', '');
  textarea.style.position = 'fixed';
  textarea.style.opacity = '0';
  document.body.appendChild(textarea);
  textarea.select();
  try {
    return document.execCommand('copy');
  } finally {
    document.body.removeChild(textarea);
  }
}

export function isPreviewableImage(name: string): boolean {
  return /\.(png|jpe?g|gif|webp|avif|bmp|svg)$/i.test(name);
}

export function isPreviewableText(name: string): boolean {
  return /\.(txt|md|markdown|json|toml|ya?ml|csv|log|js|ts|rs|py|sh|css|html|xml)$/i.test(name);
}

export function isPreviewablePdf(name: string): boolean {
  return /\.pdf$/i.test(name);
}
