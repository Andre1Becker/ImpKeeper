// Renders PNG exports from the SVG sources.
import { Resvg } from '@resvg/resvg-js';
import { readFileSync, writeFileSync, mkdirSync } from 'node:fs';
import { dirname } from 'node:path';

const root = 'out/synapbench-brand';

const renderPng = (source, target, fitWidth) => {
  const svg = readFileSync(`${root}/${source}`, 'utf8');
  const resvg = new Resvg(svg, { fitTo: { mode: 'width', value: fitWidth }, font: { loadSystemFonts: false } });
  mkdirSync(dirname(`${root}/${target}`), { recursive: true });
  writeFileSync(`${root}/${target}`, resvg.render().asPng());
};

const iconSourceForSize = (size) => {
  if (size <= 32) return 'app-icon/synapbench-app-icon-small.svg';
  if (size <= 64) return 'app-icon/synapbench-app-icon-flat.svg';
  return 'app-icon/synapbench-app-icon.svg';
};

for (const size of [16, 22, 24, 32, 48, 64, 128, 256, 512]) {
  renderPng(iconSourceForSize(size), `linux/hicolor/${size}x${size}/apps/synapbench.png`, size);
}
for (const size of [64, 128, 256, 512, 1024]) {
  renderPng(iconSourceForSize(size), `app-icon/png/synapbench-app-icon-${size}.png`, size);
}
for (const size of [16, 32, 48]) {
  renderPng('symbol/synapbench-symbol-small.svg', `web/favicon-${size}.png`, size);
}
renderPng('app-icon/synapbench-app-icon.svg', 'web/apple-touch-icon.png', 180);
renderPng('app-icon/synapbench-app-icon.svg', 'web/icon-192.png', 192);
renderPng('app-icon/synapbench-app-icon.svg', 'web/icon-512.png', 512);

for (const size of [64, 128, 256, 512, 1024]) {
  renderPng('symbol/synapbench-symbol.svg', `symbol/png/synapbench-symbol-${size}.png`, size);
  renderPng('symbol/synapbench-symbol-glow.svg', `symbol/png/synapbench-symbol-glow-${size}.png`, size);
}

const logos = [
  'logo-horizontal-dark-bg', 'logo-horizontal-light-bg', 'logo-horizontal-dark-bg-glow',
  'logo-stacked-dark-bg', 'logo-stacked-light-bg', 'logo-stacked-dark-bg-glow',
  'wordmark-dark-bg', 'wordmark-light-bg',
];
for (const name of logos) {
  renderPng(`logo/synapbench-${name}.svg`, `logo/png/synapbench-${name}-1x.png`, 600);
  renderPng(`logo/synapbench-${name}.svg`, `logo/png/synapbench-${name}-2x.png`, 1200);
}

renderPng('github/social-preview.svg', 'github/social-preview.png', 1280);
renderPng('github/readme-hero-dark.svg', 'github/readme-hero-dark.png', 1280);
renderPng('github/readme-hero-light.svg', 'github/readme-hero-light.png', 1280);
renderPng('github/readme-hero-dark.svg', 'github/readme-hero-dark@2x.png', 2560);
renderPng('github/readme-hero-light.svg', 'github/readme-hero-light@2x.png', 2560);
