// A static export: `tenx web` embeds web/out in the binary and serves it, so
// the page has no server of its own — no SSR, no API routes, no rewrites.
import { createHash } from 'node:crypto';
import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join } from 'node:path';

// The paths below are this folder's, wherever `next` runs from.
const here = import.meta.dirname;

// Next names a build at random, and writes the name into every page, so two
// builds of the same code would differ — and `tenx web`'s build id, a digest
// of the embedded page, would make every open page reload after an upgrade
// that changed only the binary. Named after the code instead.
function sourceHash() {
  const hash = createHash('sha256');
  const add = (path) => {
    if (statSync(join(here, path)).isDirectory()) {
      // Hidden and backup files (.DS_Store, an editor's swap file) are no
      // part of the page.
      for (const name of readdirSync(join(here, path)).sort()) {
        if (!name.startsWith('.') && !name.endsWith('~')) add(join(path, name));
      }
    } else {
      hash.update(path).update('\0').update(readFileSync(join(here, path))).update('\0');
    }
  };
  for (const path of ['src', 'public', 'package.json', 'pnpm-lock.yaml', 'next.config.mjs', 'tsconfig.json']) add(path);
  return hash.digest('hex').slice(0, 20);
}

/** @type {import('next').NextConfig} */
const nextConfig = {
  output: 'export',
  images: { unoptimized: true },
  reactStrictMode: true,
  devIndicators: false,
  generateBuildId: sourceHash,
};

export default nextConfig;
