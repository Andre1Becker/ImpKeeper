import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';

// Brand invariants for the adopted neon kit (ADR 0153): the web mirror stays
// byte-identical, the public images keep their sizes, the Tauri icon is the
// 512 px app icon and no retired palette colour or supplied mark survives in
// the shell, the brand document or the README.
const uiRoot = process.cwd();
const repoRoot = resolve(uiRoot, '..');
const brand = resolve(repoRoot, 'Assets/brand');

const pngSize = (file: string) => {
  const b = readFileSync(file);
  expect(b.subarray(0, 8)).toEqual(Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]));
  return { width: b.readUInt32BE(16), height: b.readUInt32BE(20) };
};

describe('ImpKeeper brand kit', () => {
  it('mirrors Assets/brand/web into the web app public folder byte for byte', () => {
    const src = resolve(brand, 'web');
    const dst = resolve(uiRoot, 'apps/web/public/brand');
    const names = readdirSync(src).sort();
    expect(readdirSync(dst).sort()).toEqual(names);
    for (const n of names) {
      expect(readFileSync(resolve(dst, n)).equals(readFileSync(resolve(src, n)))).toBe(true);
    }
    for (const n of [
      'favicon.svg',
      'favicon.ico',
      'favicon-16.png',
      'favicon-32.png',
      'favicon-48.png',
      'apple-touch-icon.png',
      'icon-192.png',
      'icon-512.png',
    ]) {
      expect(names).toContain(n);
    }
  });

  it('keeps the expected sizes of the public web and GitHub images', () => {
    expect(pngSize(resolve(brand, 'web/apple-touch-icon.png'))).toEqual({
      width: 180,
      height: 180,
    });
    expect(pngSize(resolve(brand, 'web/icon-192.png'))).toEqual({ width: 192, height: 192 });
    expect(pngSize(resolve(brand, 'web/icon-512.png'))).toEqual({ width: 512, height: 512 });
    const github = [
      ['github/readme-hero-dark.png', 1280, 400],
      ['github/readme-hero-light.png', 1280, 400],
      ['github/readme-hero-dark@2x.png', 2560, 800],
      ['github/readme-hero-light@2x.png', 2560, 800],
      ['github/social-preview.png', 1280, 640],
    ] as const;
    for (const [file, width, height] of github) {
      expect(pngSize(resolve(brand, file))).toEqual({ width, height });
    }
  });

  it('uses the 512 px app icon as the Tauri icon', () => {
    expect(
      readFileSync(resolve(uiRoot, 'apps/desktop/src-tauri/icons/icon.png')).equals(
        readFileSync(resolve(brand, 'web/icon-512.png')),
      ),
    ).toBe(true);
  });

  it('keeps the neon palette and drops the retired one in the shell and brand docs', () => {
    const css = readFileSync(
      resolve(uiRoot, 'packages/design-system/src/styles/components.css'),
      'utf8',
    );
    expect(css).toContain('#c2007a');
    expect(css).not.toMatch(/e4507a|c7365f/i);
    const shell = readFileSync(
      resolve(uiRoot, 'packages/design-system/src/components/Shell.tsx'),
      'utf8',
    );
    expect(shell).toContain('sb-brand-head');
    expect(shell).toContain('M16 11H12.5L4.5 4');
    expect(shell).not.toContain('M119.8 45.5');
    const doc = readFileSync(resolve(repoRoot, 'docs/brand.md'), 'utf8');
    expect(doc).toContain('#FF007F');
    expect(doc).toContain('#C2007A');
    expect(doc).toContain('C2007A');
    expect(doc).not.toMatch(/E4507A|C7365F|0B0F17/i);
    const readme = readFileSync(resolve(repoRoot, 'README.md'), 'utf8');
    expect(readme).toContain('Assets/brand/LICENSE.md');
    expect(existsSync(resolve(brand, 'LICENSE.md'))).toBe(true);
    expect(readFileSync(resolve(brand, 'LICENSE.md'), 'utf8')).toContain('not');
    expect(existsSync(resolve(repoRoot, 'Assets/impkeeper-brand-assets'))).toBe(false);
  });

  it('references only existing local brand images and links from README and Assets/Info.md', () => {
    const readme = readFileSync(resolve(repoRoot, 'README.md'), 'utf8');
    const images = [...readme.matchAll(/Assets\/brand\/[A-Za-z0-9_./@-]+\.(?:png|svg|ico)/g)];
    expect(images.length).toBeGreaterThan(0);
    for (const m of images) {
      expect(existsSync(resolve(repoRoot, m[0]))).toBe(true);
    }
    const info = readFileSync(resolve(repoRoot, 'Assets/Info.md'), 'utf8');
    const links = [...info.matchAll(/\]\(([^)]+)\)/g)]
      .map((m) => m[1] ?? '')
      .filter((t) => t.length > 0 && !t.startsWith('http'));
    expect(links.length).toBeGreaterThan(0);
    for (const target of links) {
      expect(existsSync(resolve(repoRoot, 'Assets', target))).toBe(true);
    }
    const masters = readdirSync(resolve(brand, 'source/masters')).sort();
    expect(masters).toEqual(['emblem-mono.svg', 'emblem-neon.svg', 'favicon.svg', 'wordmark.svg']);
  });
});
