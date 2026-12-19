export const FLAKE_POLICY_LABEL: string;
export const FLAKE_POLICY_VERSION: number;
export const MAX_QUARANTINED: number;

export interface FlakeQuarantineEntry {
  test: string;
  owner: string;
  reason: string;
}

export interface FlakePolicy {
  version: number;
  critical: string[];
  quarantined: FlakeQuarantineEntry[];
}

export type FlakePolicyResult = { ok: true; policy: FlakePolicy } | { ok: false; errors: string[] };

export function quarantineGrepInvert(policy: FlakePolicy | null): RegExp | null;
export function validateFlakePolicy(input: unknown, knownTests: string[]): FlakePolicyResult;
export function collectPlaywrightTestTitles(e2eDir: string): string[];
export function loadFlakePolicy(policyPath: string, e2eDir: string): FlakePolicyResult;
