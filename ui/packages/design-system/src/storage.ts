/**
 * Local storage key takeover from the pre-rename `synapbench.*` prefix to
 * `impkeeper.*`. Reads stay fail-closed: callers validate the returned raw
 * value unchanged.
 */

export interface KeyValueStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
  removeItem?(key: string): void;
}

const CURRENT_KEY_PREFIX = 'impkeeper.';
const LEGACY_KEY_PREFIX = 'synapbench.';

/** Returns the legacy `synapbench.*` counterpart of an `impkeeper.*` key, or `null`. */
export function legacyStorageKey(key: string): string | null {
  if (!key.startsWith(CURRENT_KEY_PREFIX)) {
    return null;
  }
  return `${LEGACY_KEY_PREFIX}${key.slice(CURRENT_KEY_PREFIX.length)}`;
}

/**
 * Reads `key` from `storage`. When `key` is absent and the same key with the
 * `synapbench.` prefix exists, copies the raw value to `key` and then removes
 * the legacy key. If writing `key` fails, returns the legacy value unchanged
 * and leaves the legacy key intact. An existing value at `key` always wins.
 */
export function readWithLegacyTakeover(storage: KeyValueStorage, key: string): string | null {
  const current = storage.getItem(key);
  if (current !== null) {
    return current;
  }
  const legacyKey = legacyStorageKey(key);
  if (legacyKey === null) {
    return null;
  }
  const legacy = storage.getItem(legacyKey);
  if (legacy === null) {
    return null;
  }
  try {
    storage.setItem(key, legacy);
  } catch {
    return legacy;
  }
  if (typeof storage.removeItem === 'function') {
    try {
      storage.removeItem(legacyKey);
    } catch {
      // The migrated value is already stored under the new key, which always wins.
    }
  }
  return legacy;
}

/**
 * Best-effort cleanup of a legacy `synapbench.*` key after a value has already
 * been written under `key`.
 */
export function removeLegacyStorageKey(storage: KeyValueStorage, key: string): void {
  if (typeof storage.removeItem !== 'function') {
    return;
  }
  const legacyKey = legacyStorageKey(key);
  if (legacyKey === null) {
    return;
  }
  try {
    if (storage.getItem(legacyKey) !== null) {
      storage.removeItem(legacyKey);
    }
  } catch {
    // The new key already wins on subsequent reads.
  }
}
