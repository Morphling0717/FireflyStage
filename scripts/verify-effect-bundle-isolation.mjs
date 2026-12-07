#!/usr/bin/env node
/**
 * Verifies strict physical Vite bundle isolation between FireflyStage's lightweight pages
 * (`index.html`, `overlay.html`, `desktop-lyrics.html`) and the standalone Effect Lyrics
 * OBS source (`effect.html`).
 *
 * Fails with exit code 1 if ANY lightweight entry statically pulls in pixi, three,
 * paper-shaders, framer-motion, or folia-effect chunks.
 */
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const distDir = path.resolve(repoRoot, "apps/desktop/dist");
if (!fs.existsSync(distDir)) {
  console.error(`[isolation] dist dir not found: ${distDir}`);
  process.exit(1);
}

const FORBIDDEN_CHUNKS = [
  /vendor-pixi/i,
  /vendor-three/i,
  /vendor-shaders/i,
  /vendor-motion/i,
  /VisualizerFume|VisualizerCadenza|VisualizerMonet|VisualizerPendolo|VisualizerSonnet|VisualizerLumiere|VisualizerHanabi|VisualizerMachi|VisualizerDiorama|VisualizerNebbia|VisualizerTempera/i,
];

function extractHtmlAssets(htmlPath) {
  const html = fs.readFileSync(htmlPath, "utf8");
  const refs = new Set();
  for (const m of html.matchAll(/(?:src|href)=["']\/?(assets\/[^"']+\.js)["']/g)) {
    refs.add(m[1]);
  }
  return [...refs];
}

function collectStaticJsClosure(initialRelAssets) {
  const visited = new Set();
  const queue = [...initialRelAssets];
  while (queue.length) {
    const rel = queue.shift();
    if (visited.has(rel)) continue;
    visited.add(rel);
    const full = path.join(distDir, rel);
    if (!fs.existsSync(full)) continue;
    const code = fs.readFileSync(full, "utf8");
    // Follow ONLY static ES `import ... from "./xxx.js"` / `import"./xxx.js"` (not dynamic `import(...)`)
    for (const m of code.matchAll(/(?:from|import)\s*["'](\.\/[^"']+\.js)["']/g)) {
      const target = path.posix.normalize(path.posix.join(path.posix.dirname(rel), m[1]));
      if (!visited.has(target)) queue.push(target);
    }
  }
  return [...visited];
}

let failed = false;
for (const page of ["index.html", "overlay.html", "desktop-lyrics.html"]) {
  const htmlPath = path.join(distDir, page);
  if (!fs.existsSync(htmlPath)) {
    console.error(`[isolation] missing built page: ${page}`);
    failed = true;
    continue;
  }
  const entryAssets = extractHtmlAssets(htmlPath);
  const closure = collectStaticJsClosure(entryAssets);
  const violations = closure.filter((asset) => FORBIDDEN_CHUNKS.some((re) => re.test(asset)));
  if (violations.length > 0) {
    console.error(`[isolation] FAIL ${page} statically pulls forbidden effect chunks:`, violations);
    failed = true;
  } else {
    console.log(`[isolation] PASS ${page} (static JS chunks: ${closure.join(", ")})`);
  }
}

const effectHtml = path.join(distDir, "effect.html");
if (!fs.existsSync(effectHtml)) {
  console.error("[isolation] FAIL missing dist/effect.html");
  failed = true;
} else {
  const effectAssets = extractHtmlAssets(effectHtml);
  console.log(`[isolation] PASS effect.html present (entry chunks: ${effectAssets.join(", ")})`);
}

if (failed) process.exit(1);
console.log("[isolation] ALL BUNDLE ISOLATION CHECKS PASSED.");
