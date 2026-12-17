export function makeSource(lines: number): string {
  const out: string[] = [];
  for (let i = 0; i < lines; i += 1) {
    const n = i + 1;
    switch (i % 8) {
      case 0:
        out.push(`// module step ${n}: fixture for WP12 editor validation`);
        break;
      case 1:
        out.push(`export function step${n}(value) {`);
        break;
      case 2:
        out.push(`  const current = (value ?? 0) + ${n};`);
        break;
      case 3:
        out.push(`  if (current % ${2 + (i % 5)} === 0) return current;`);
        break;
      case 4:
        out.push(`  return current * 2 + ${i % 7};`);
        break;
      case 5:
        out.push('}');
        break;
      case 6:
        out.push(`export const step${n}Label = "step-${n}";`);
        break;
      default:
        out.push(`// trailing note ${n}`);
        break;
    }
  }
  return out.join('\n');
}

export function makeModified(source: string): string {
  return source
    .split('\n')
    .map((line, i) => {
      if (i % 10 === 3) return `${line} // changed`;
      if (i % 37 === 2) return line.replace('const', 'let');
      return line;
    })
    .join('\n');
}
