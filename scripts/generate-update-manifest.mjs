#!/usr/bin/env node
// Generate an Ed25519-signed FireflyStage update manifest (`latest.json`) and optional `SHA256SUMS.txt`
// for the China-accessible Hong Kong mirror (`https://firefly.uliuli.cn/updates/latest.json`).
//
// Usage:
//   node scripts/generate-update-manifest.mjs \
//     --version 0.4.0 \
//     --setup target/release/bundle/nsis/FireflyStage_0.4.0_x64-setup.exe \
//     --notes-file target/release/release-notes.md \
//     --out target/release/latest.json
//
// Reads Ed25519 PKCS#8 PEM private key from env `FIREFLY_UPDATE_PRIVATE_KEY` or `--key-file <path>`.

import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);

function parseArgs(argv) {
  const out = {};
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg.startsWith('--')) {
      const key = arg.slice(2);
      const val = argv[i + 1];
      if (val === undefined || val.startsWith('--')) {
        out[key] = 'true';
      } else {
        out[key] = val;
        i++;
      }
    }
  }
  return out;
}

export function canonicalPayload(manifest) {
  return JSON.stringify({
    schema: manifest.schema,
    version: manifest.version,
    title: manifest.title,
    publishedAt: manifest.publishedAt,
    notes: manifest.notes,
    releasePageUrl: manifest.releasePageUrl,
    windows: {
      fileName: manifest.windows.fileName,
      size: manifest.windows.size,
      sha256: manifest.windows.sha256,
      urls: manifest.windows.urls,
    },
  });
}

export function signManifest(manifest, privateKeyPem) {
  const payload = Buffer.from(canonicalPayload(manifest), 'utf8');
  const sig = crypto.sign(null, payload, privateKeyPem);
  return { ...manifest, signature: sig.toString('base64') };
}

function readPackageVersion() {
  const pkgPath = path.resolve(__dirname, '../apps/desktop/package.json');
  const pkg = JSON.parse(fs.readFileSync(pkgPath, 'utf8'));
  return String(pkg.version || '').trim();
}

function run() {
  const args = parseArgs(process.argv.slice(2));
  const version = (args.version || readPackageVersion()).replace(/^[vV]/, '');
  if (!/^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(version)) {
    throw new Error(`Invalid semver version: "${version}"`);
  }

  const setupPath = path.resolve(
    args.setup || path.resolve(__dirname, `../target/release/bundle/nsis/FireflyStage_${version}_x64-setup.exe`)
  );
  if (!fs.existsSync(setupPath)) {
    throw new Error(`Setup installer not found: ${setupPath}`);
  }

  const outPath = path.resolve(args.out || path.join(path.dirname(setupPath), 'latest.json'));
  const feedOrigin = (args['feed-origin'] || 'https://firefly.uliuli.cn').replace(/\/+$/, '');
  const repo = (args.repo || 'Morphling0717/FireflyStage').trim();
  const title = (args.title || `萤幕 FireflyStage v${version}`).trim();
  const fileName = path.basename(setupPath);

  if (!/^FireflyStage_[0-9A-Za-z._-]+-setup\.exe$/.test(fileName)) {
    throw new Error(`Unexpected installer filename "${fileName}"; expected FireflyStage_<ver>_x64-setup.exe`);
  }

  const bytes = fs.readFileSync(setupPath);
  const sha256 = crypto.createHash('sha256').update(bytes).digest('hex').toLowerCase();

  let notes = '';
  if (args['notes-file'] && fs.existsSync(args['notes-file'])) {
    const rawNotes = fs.readFileSync(args['notes-file'], 'utf8').replace(/\r\n/g, '\n').trim();
    notes = Array.from(rawNotes).slice(0, 2400).join('');
  }

  let privateKeyPem = process.env.FIREFLY_UPDATE_PRIVATE_KEY || '';
  if (!privateKeyPem && args['key-file']) {
    privateKeyPem = fs.readFileSync(path.resolve(args['key-file']), 'utf8');
  }
  if (!privateKeyPem.trim()) {
    throw new Error('Missing Ed25519 private key (set FIREFLY_UPDATE_PRIVATE_KEY or pass --key-file)');
  }

  const baseManifest = {
    schema: 1,
    version,
    title,
    publishedAt: new Date().toISOString(),
    notes,
    releasePageUrl: `https://github.com/${repo}/releases/tag/v${version}`,
    windows: {
      fileName,
      size: bytes.length,
      sha256,
      urls: [
        `${feedOrigin}/updates/${encodeURIComponent(fileName)}`,
        `https://github.com/${repo}/releases/download/v${version}/${encodeURIComponent(fileName)}`,
      ],
    },
  };

  const signed = signManifest(baseManifest, privateKeyPem);
  fs.mkdirSync(path.dirname(outPath), { recursive: true });
  fs.writeFileSync(outPath, JSON.stringify(signed, null, 2) + '\n', 'utf8');

  if (args['sha256-out']) {
    const sums = [`${sha256}  ${fileName}`];
    if (args.msi && fs.existsSync(args.msi)) {
      const msiBytes = fs.readFileSync(args.msi);
      const msiSha = crypto.createHash('sha256').update(msiBytes).digest('hex').toLowerCase();
      sums.push(`${msiSha}  ${path.basename(args.msi)}`);
    }
    const shaOut = path.resolve(args['sha256-out']);
    fs.mkdirSync(path.dirname(shaOut), { recursive: true });
    fs.writeFileSync(shaOut, sums.join('\n') + '\n', 'utf8');
  }

  console.log(`Signed update manifest written to ${outPath}`);
  console.log(`version=${version} file=${fileName} size=${bytes.length} sha256=${sha256}`);
}

if (process.argv[1] && path.resolve(process.argv[1]) === __filename) {
  run();
}
