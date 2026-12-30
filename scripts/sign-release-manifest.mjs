#!/usr/bin/env node
// ─────────────────────────────────────────────────────────────────────────────
// sign-release-manifest.mjs — Tools3000 官方发布清单 Ed25519 签名与验签门禁
//
// 单一事实源 (SSOT)：
//   - 公钥直接从 crates/t3k-update/src/constants.rs 解析，零重复硬编码；
//   - 签发格式严格对齐纯 Rust Ed25519 解析器：`tools3000-ed25519-v1 <keyId> <base64-64-bytes>\n`；
//   - 签发后立即执行公钥一致性 + 验签 + 文件 SHA-256 闭环强断言，防止密钥错配发出坏包。
// ─────────────────────────────────────────────────────────────────────────────

import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const REPO_ROOT = path.resolve(__dirname, '..');
const KEYS_SOURCE_PATH = path.join(REPO_ROOT, 'crates', 't3k-update', 'src', 'constants.rs');
const SCHEME = 'tools3000-ed25519-v1';
const ED25519_SPKI_PREFIX = Buffer.from('302a300506032b6570032100', 'hex');

function loadOfficialPublicKeysFromSource() {
  const src = fs.readFileSync(KEYS_SOURCE_PATH, 'utf8');
  const keys = new Map();
  const re = /key_id\s*:\s*"([a-zA-Z0-9._-]+)"\s*,\s*public_key_hex\s*:\s*"([0-9a-fA-F]{64})"/g;
  let m;
  while ((m = re.exec(src)) !== null) {
    keys.set(m[1], m[2].toLowerCase());
  }
  if (keys.size === 0) {
    throw new Error(`No official Ed25519 public keys parsed from ${KEYS_SOURCE_PATH}`);
  }
  return keys;
}

function publicKeyFromRawHex(hex) {
  const raw = Buffer.from(hex, 'hex');
  if (raw.length !== 32) {
    throw new Error(`Invalid raw Ed25519 public key length: ${raw.length}`);
  }
  const spkiDer = Buffer.concat([ED25519_SPKI_PREFIX, raw]);
  return crypto.createPublicKey({ key: spkiDer, format: 'der', type: 'spki' });
}

function rawHexFromPublicKey(pubKeyObj) {
  const der = pubKeyObj.export({ format: 'der', type: 'spki' });
  if (der.length !== 44 || !der.subarray(0, 12).equals(ED25519_SPKI_PREFIX)) {
    throw new Error(`Unexpected Ed25519 SPKI DER length/prefix (${der.length})`);
  }
  return der.subarray(12).toString('hex');
}

function parseArgs(argv) {
  const cmd = argv[2];
  const opts = {};
  for (let i = 3; i < argv.length; i++) {
    const a = argv[i];
    if (a.startsWith('--')) {
      const k = a.slice(2);
      const next = argv[i + 1];
      if (next && !next.startsWith('--')) {
        opts[k] = next;
        i++;
      } else {
        opts[k] = true;
      }
    }
  }
  return { cmd, opts };
}

function parseSigText(sigText) {
  const clean = sigText.replace(/^\uFEFF/, '');
  for (const rawLine of clean.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line || line.startsWith('#')) continue;
    const parts = line.split(/\s+/);
    if (parts.length !== 3) {
      throw new Error(`Malformed signature line: expected 3 tokens, got ${parts.length}`);
    }
    const [scheme, keyId, sigB64] = parts;
    if (scheme !== SCHEME) {
      throw new Error(`Unsupported signature scheme: ${scheme}`);
    }
    const sigBuf = Buffer.from(sigB64, 'base64');
    if (sigBuf.length !== 64) {
      throw new Error(`Invalid Ed25519 signature byte length: ${sigBuf.length}`);
    }
    return { scheme, keyId, sigB64, sigBuf };
  }
  throw new Error('Signature file is empty');
}

function verifyManifestHashes(manifestBytes, artifactsDir) {
  const text = manifestBytes.toString('utf8').replace(/^\uFEFF/, '');
  let checked = 0;
  for (const rawLine of text.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line) continue;
    const m = /^([0-9a-fA-F]{64})\s+\*?(.+)$/.exec(line);
    if (!m) {
      throw new Error(`Malformed SHA256SUMS line: ${line}`);
    }
    const expected = m[1].toLowerCase();
    const filename = m[2].trim();
    const targetPath = path.join(artifactsDir, filename);
    if (!fs.existsSync(targetPath)) {
      throw new Error(`Artifact listed in SHA256SUMS.txt not found: ${targetPath}`);
    }
    const actual = crypto.createHash('sha256').update(fs.readFileSync(targetPath)).digest('hex');
    if (actual !== expected) {
      throw new Error(`SHA-256 mismatch for ${filename}: expected=${expected}, actual=${actual}`);
    }
    checked++;
  }
  if (checked === 0) {
    throw new Error('SHA256SUMS.txt contains zero valid entries');
  }
  return checked;
}

function cmdSign(opts) {
  const manifestPath = path.resolve(opts.manifest || path.join('Output', 'SHA256SUMS.txt'));
  const sigPath = path.resolve(opts.out || `${manifestPath}.sig`);
  const keyId = String(opts['key-id'] || 't3k-rel-2026').trim();
  const privPem = process.env.RELEASE_ED25519_PRIVATE_KEY || '';
  if (!privPem.trim()) {
    throw new Error('Missing environment variable RELEASE_ED25519_PRIVATE_KEY');
  }
  if (!fs.existsSync(manifestPath)) {
    throw new Error(`Manifest file not found: ${manifestPath}`);
  }

  const officialKeys = loadOfficialPublicKeysFromSource();
  const expectedPubHex = officialKeys.get(keyId);
  if (!expectedPubHex) {
    throw new Error(`Key ID '${keyId}' is not registered in ${KEYS_SOURCE_PATH}`);
  }

  const privKey = crypto.createPrivateKey(privPem);
  const derivedPub = crypto.createPublicKey(privKey);
  const derivedHex = rawHexFromPublicKey(derivedPub);
  if (derivedHex !== expectedPubHex) {
    throw new Error(
      `RELEASE_ED25519_PRIVATE_KEY does NOT match official public key for '${keyId}' in crates/t3k-update/src/constants.rs (derived=${derivedHex.slice(0, 12)}..., expected=${expectedPubHex.slice(0, 12)}...)`,
    );
  }

  const manifestBytes = fs.readFileSync(manifestPath);
  if (manifestBytes.length === 0) {
    throw new Error(`Manifest file is empty: ${manifestPath}`);
  }

  const sigBuf = crypto.sign(null, manifestBytes, privKey);
  if (sigBuf.length !== 64 || !crypto.verify(null, manifestBytes, derivedPub, sigBuf)) {
    throw new Error('Immediate Ed25519 self-verification failed');
  }

  const sigLine = `${SCHEME} ${keyId} ${sigBuf.toString('base64')}\n`;
  fs.writeFileSync(sigPath, sigLine, 'ascii');
  console.log(`[OK] Signed ${path.basename(manifestPath)} -> ${path.basename(sigPath)} (keyId=${keyId}, pub=${expectedPubHex.slice(0, 12)}...)`);
}

function cmdVerify(opts) {
  const manifestPath = path.resolve(opts.manifest || path.join('Output', 'SHA256SUMS.txt'));
  const sigPath = path.resolve(opts.sig || `${manifestPath}.sig`);
  const artifactsDir = path.resolve(opts['artifacts-dir'] || path.dirname(manifestPath));

  if (!fs.existsSync(manifestPath)) {
    throw new Error(`Manifest file not found: ${manifestPath}`);
  }
  if (!fs.existsSync(sigPath)) {
    throw new Error(`Signature file not found: ${sigPath}`);
  }

  const officialKeys = loadOfficialPublicKeysFromSource();
  const manifestBytes = fs.readFileSync(manifestPath);
  const sigText = fs.readFileSync(sigPath, 'utf8');
  const parsed = parseSigText(sigText);

  const pubHex = officialKeys.get(parsed.keyId);
  if (!pubHex) {
    throw new Error(`Signature keyId '${parsed.keyId}' not found in crates/t3k-update/src/constants.rs`);
  }

  const pubKey = publicKeyFromRawHex(pubHex);
  const ok = crypto.verify(null, manifestBytes, pubKey, parsed.sigBuf);
  if (!ok) {
    throw new Error(`Ed25519 signature verification FAILED for ${manifestPath} (keyId=${parsed.keyId})`);
  }

  const checkedCount = opts['skip-artifacts'] ? 0 : verifyManifestHashes(manifestBytes, artifactsDir);
  console.log(
    `[OK] Verified ${path.basename(manifestPath)} + ${path.basename(sigPath)} against crates/t3k-update/src/constants.rs (keyId=${parsed.keyId}, artifactsChecked=${checkedCount})`,
  );
}

try {
  const { cmd, opts } = parseArgs(process.argv);
  if (cmd === 'sign') {
    cmdSign(opts);
  } else if (cmd === 'verify') {
    cmdVerify(opts);
  } else {
    console.error('Usage: node scripts/sign-release-manifest.mjs <sign|verify> [--manifest path] [--out|--sig path] [--artifacts-dir dir]');
    process.exit(2);
  }
} catch (err) {
  console.error(`[ERROR] ${err instanceof Error ? err.message : String(err)}`);
  process.exit(1);
}
