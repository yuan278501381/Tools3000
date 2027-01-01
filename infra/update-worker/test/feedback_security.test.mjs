import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import zlib from 'node:zlib';
import cryptoNode from 'node:crypto';
import { fileURLToPath } from 'node:url';

import { containsExecutableMagic } from '../src/media_security.js';
import worker, {
  MAX_IMAGE_DIM,
  MAX_IMAGE_PIXELS,
  MAX_ANIM_DIM,
  MAX_ANIM_PIXELS,
  MAX_ANIM_FRAMES,
  validateAndSanitizeFeedbackMedia,
  resolveFeedbackAssetOrigin,
  getFeedbackMediaBaseOrigin,
  sha256HexBytes,
  sha256HexUtf8,
  verifyGitHubWebhookSignature,
} from '../src/index.js';

const __dirname = path.dirname(fileURLToPath(import.meta.url));

// ── Binary fixture builders (real valid containers for security testing) ─────

const CRC_TABLE = (() => {
  const tbl = new Uint32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) {
      c = (c & 1) ? (0xEDB88320 ^ (c >>> 1)) : (c >>> 1);
    }
    tbl[n] = c >>> 0;
  }
  return tbl;
})();

function crc32(bytes) {
  let c = 0xFFFFFFFF;
  for (let i = 0; i < bytes.length; i++) {
    c = CRC_TABLE[(c ^ bytes[i]) & 0xFF] ^ (c >>> 8);
  }
  return (c ^ 0xFFFFFFFF) >>> 0;
}

function concatBytes(...arrays) {
  let total = 0;
  for (const a of arrays) total += a.byteLength;
  const out = new Uint8Array(total);
  let pos = 0;
  for (const a of arrays) {
    out.set(a, pos);
    pos += a.byteLength;
  }
  return out;
}

function ascii(str) {
  const out = new Uint8Array(str.length);
  for (let i = 0; i < str.length; i++) out[i] = str.charCodeAt(i);
  return out;
}

function u32be(v) {
  return new Uint8Array([(v >>> 24) & 0xFF, (v >>> 16) & 0xFF, (v >>> 8) & 0xFF, v & 0xFF]);
}

function u32le(v) {
  return new Uint8Array([v & 0xFF, (v >>> 8) & 0xFF, (v >>> 16) & 0xFF, (v >>> 24) & 0xFF]);
}

function u24le(v) {
  return new Uint8Array([v & 0xFF, (v >>> 8) & 0xFF, (v >>> 16) & 0xFF]);
}

function u16be(v) {
  return new Uint8Array([(v >>> 8) & 0xFF, v & 0xFF]);
}

function u16le(v) {
  return new Uint8Array([v & 0xFF, (v >>> 8) & 0xFF]);
}

function makePngChunk(type, data) {
  const typeBytes = ascii(type);
  const crcInput = concatBytes(typeBytes, data);
  return concatBytes(u32be(data.byteLength), typeBytes, data, u32be(crc32(crcInput)));
}

function makeValidPng({ width = 2, height = 2, extraChunks = [], rawPixels = null } = {}) {
  const sig = new Uint8Array([0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]);
  const ihdrData = concatBytes(
    u32be(width),
    u32be(height),
    new Uint8Array([8, 2, 0, 0, 0]) // 8-bit RGB
  );
  // Small synthetic scanline payload for large test dimensions (pixel bomb test) or exact raw pixels
  const scanlines = rawPixels || new Uint8Array([
    0, 0xFF, 0x00, 0x11, 0x22, 0x33, 0x44,
    0, 0x55, 0x66, 0x77, 0x88, 0x99, 0xAA,
  ]);
  const compressed = new Uint8Array(zlib.deflateSync(scanlines));
  return concatBytes(
    sig,
    makePngChunk('IHDR', ihdrData),
    ...extraChunks.map((c) => makePngChunk(c.type, c.data)),
    makePngChunk('IDAT', compressed),
    makePngChunk('IEND', new Uint8Array(0))
  );
}

function extractPngIdatData(pngBytes) {
  let off = 8;
  const parts = [];
  while (off + 12 <= pngBytes.length) {
    const len = ((pngBytes[off] << 24) | (pngBytes[off + 1] << 16) | (pngBytes[off + 2] << 8) | pngBytes[off + 3]) >>> 0;
    const type = String.fromCharCode(pngBytes[off + 4], pngBytes[off + 5], pngBytes[off + 6], pngBytes[off + 7]);
    if (type === 'IDAT') {
      parts.push(pngBytes.subarray(off + 8, off + 8 + len));
    }
    off += 12 + len;
    if (type === 'IEND') break;
  }
  return new Uint8Array(zlib.inflateSync(concatBytes(...parts)));
}

function makeJpegSegment(marker, payload) {
  return concatBytes(new Uint8Array([0xFF, marker]), u16be(payload.byteLength + 2), payload);
}

function makeValidJpeg({ width = 16, height = 16, extraSegments = [], entropy = null } = {}) {
  const soi = new Uint8Array([0xFF, 0xD8]);
  const app0 = makeJpegSegment(0xE0, concatBytes(ascii('JFIF\0'), new Uint8Array([1, 1, 0, 0, 1, 0, 1, 0, 0])));
  const dqt = makeJpegSegment(0xDB, new Uint8Array(65).fill(1));
  const sof0 = makeJpegSegment(0xC0, concatBytes(
    new Uint8Array([8]),
    u16be(height),
    u16be(width),
    new Uint8Array([1, 1, 0x11, 0])
  ));
  const dht = makeJpegSegment(0xC4, new Uint8Array(18).fill(0));
  const sos = makeJpegSegment(0xDA, new Uint8Array([1, 1, 0, 0, 63, 0]));
  // Entropy stream with legal byte stuffing (0xFF 0x00) and RST0 marker (0xFF 0xD0)
  const scanData = entropy || new Uint8Array([0x12, 0xFF, 0x00, 0x34, 0xFF, 0xD0, 0x56, 0x78]);
  const eoi = new Uint8Array([0xFF, 0xD9]);
  return concatBytes(soi, app0, ...extraSegments, dqt, sof0, dht, sos, scanData, eoi);
}

function makeRiffChunk(fourCC, data) {
  const pad = data.byteLength & 1 ? new Uint8Array([0]) : new Uint8Array(0);
  return concatBytes(ascii(fourCC), u32le(data.byteLength), data, pad);
}

function makeWebpContainer(chunks) {
  const body = concatBytes(ascii('WEBP'), ...chunks);
  return concatBytes(ascii('RIFF'), u32le(body.byteLength), body);
}

function makeValidVp8lChunk(width = 8, height = 8) {
  const bits = ((width - 1) & 0x3FFF) | (((height - 1) & 0x3FFF) << 14);
  return makeRiffChunk('VP8L', concatBytes(new Uint8Array([0x2F]), u32le(bits), new Uint8Array([0x00, 0x00, 0x00])));
}

function makeValidVp8Chunk(width = 16, height = 12) {
  const data = concatBytes(
    new Uint8Array([0x10, 0x00, 0x00, 0x9D, 0x01, 0x2A]),
    u16le(width),
    u16le(height),
    new Uint8Array([0x00, 0x00])
  );
  return makeRiffChunk('VP8 ', data);
}

function makeValidGif({ width = 2, height = 2, extraExtensions = [] } = {}) {
  const header = concatBytes(
    ascii('GIF89a'),
    u16le(width),
    u16le(height),
    new Uint8Array([0x80, 0x00, 0x00]), // GCT present (2 colors = 6 bytes)
    new Uint8Array([0, 0, 0, 255, 255, 255])
  );
  const gce = new Uint8Array([0x21, 0xF9, 0x04, 0x00, 0x0A, 0x00, 0x00, 0x00]);
  const img = concatBytes(
    new Uint8Array([0x2C]),
    u16le(0), u16le(0), u16le(Math.min(width, 2)), u16le(Math.min(height, 2)),
    new Uint8Array([0x00, 0x02, 0x02, 0x44, 0x01, 0x00])
  );
  return concatBytes(header, gce, ...extraExtensions, img, new Uint8Array([0x3B]));
}

function makeMp4Box(type, payload, useLargeSize = false) {
  if (useLargeSize) {
    const total = 16 + payload.byteLength;
    return concatBytes(u32be(1), ascii(type), u32be(0), u32be(total), payload);
  }
  return concatBytes(u32be(8 + payload.byteLength), ascii(type), payload);
}

function makeValidMp4(extraBoxes = []) {
  const ftyp = makeMp4Box('ftyp', concatBytes(ascii('isom'), u32be(512), ascii('isomavc1')));
  const moov = makeMp4Box('moov', new Uint8Array(24).fill(0x11));
  const mdat = makeMp4Box('mdat', new Uint8Array(32).fill(0x22));
  return concatBytes(ftyp, ...extraBoxes, moov, mdat);
}

function encodeEbmlVintSize(value) {
  let width = 1;
  while (width <= 6) {
    const maxVal = (2 ** (7 * width)) - 2;
    if (value <= maxVal) break;
    width += 1;
  }
  const out = new Uint8Array(width);
  let rem = value;
  for (let i = width - 1; i >= 0; i--) {
    out[i] = rem % 256;
    rem = Math.floor(rem / 256);
  }
  out[0] |= 0x80 >>> (width - 1);
  return out;
}

function makeEbmlElement(idBytes, payload) {
  return concatBytes(new Uint8Array(idBytes), encodeEbmlVintSize(payload.byteLength), payload);
}

function makeMinimalPeBytes() {
  const pe = new Uint8Array(96);
  pe[0] = 0x4D; // 'M'
  pe[1] = 0x5A; // 'Z'
  // e_lfanew = 0x40 at offset 0x3C
  pe[0x3C] = 0x40;
  pe[0x40] = 0x50; // 'P'
  pe[0x41] = 0x45; // 'E'
  pe[0x42] = 0x00;
  pe[0x43] = 0x00;
  return pe;
}

function makeMinimalElfBytes() {
  const elf = new Uint8Array(64);
  elf[0] = 0x7F;
  elf[1] = 0x45; // 'E'
  elf[2] = 0x4C; // 'L'
  elf[3] = 0x46; // 'F'
  elf[4] = 2; // EI_CLASS = ELFCLASS64
  elf[5] = 1; // EI_DATA = ELFDATA2LSB
  elf[6] = 1; // EI_VERSION = EV_CURRENT
  return elf;
}

function makeEbmlWebm({
  docType = 'webm',
  unknownSegmentSize = false,
  unknownClusterSize = false,
  includeInfo = true,
  includeTracks = true,
  includeCluster = true,
  extraElements = [],
  trailing = new Uint8Array(0),
  clusterPayload = null,
} = {}) {
  const docTypeBytes = ascii(docType);
  const docTypeElem = makeEbmlElement([0x42, 0x82], docTypeBytes);
  const ebmlHeader = makeEbmlElement([0x1A, 0x45, 0xDF, 0xA3], docTypeElem);

  const segChildren = [];
  if (includeInfo) {
    // Info (0x1549A966): TimecodeScale (0x2AD7B1) = 1000000
    segChildren.push(makeEbmlElement([0x15, 0x49, 0xA9, 0x66], new Uint8Array([0x2A, 0xD7, 0xB1, 0x83, 0x0F, 0x42, 0x40])));
  }
  if (includeTracks) {
    // Tracks (0x1654AE6B): TrackEntry (0xAE) with TrackNumber=1, TrackType=1 (video)
    segChildren.push(makeEbmlElement([0x16, 0x54, 0xAE, 0x6B], new Uint8Array([0xAE, 0x86, 0xD7, 0x81, 0x01, 0x83, 0x81, 0x01])));
  }
  for (const elem of extraElements) {
    segChildren.push(elem);
  }
  if (includeCluster) {
    const clusterBody = clusterPayload || new Uint8Array([0xE7, 0x81, 0x00]); // Timecode=0
    const cluster = unknownClusterSize
      ? concatBytes(new Uint8Array([0x1F, 0x43, 0xB6, 0x75, 0xFF]), clusterBody)
      : makeEbmlElement([0x1F, 0x43, 0xB6, 0x75], clusterBody);
    segChildren.push(cluster);
  }

  const segBody = concatBytes(...segChildren);
  const segSizeBytes = unknownSegmentSize
    ? new Uint8Array([0xFF]) // 1-byte unknown-size VINT
    : encodeEbmlVintSize(segBody.byteLength);
  const segment = concatBytes(new Uint8Array([0x18, 0x53, 0x80, 0x67]), segSizeBytes, segBody);
  return concatBytes(ebmlHeader, segment, trailing);
}

function createSecurityMockD1({ enable0003Tables = true } = {}) {
  const nonces = new Map();
  const rateBuckets = new Map();
  const assets = new Map();
  const assetChunks = new Map();
  const blockedHashes = new Map();
  const issueAssets = new Map();

  function execStmt(sql, params) {
    const normalized = sql.replace(/\s+/g, ' ').trim();

    if (!enable0003Tables && (normalized.includes('feedback_blocked_hashes') || normalized.includes('feedback_issue_assets'))) {
      throw new Error('D1_ERROR: no such table');
    }

    if (normalized.startsWith('DELETE FROM feedback_pow_nonces WHERE expires_at <= ?1')) {
      const nowSec = Number(params[0]);
      for (const [k, exp] of nonces.entries()) {
        if (exp <= nowSec) nonces.delete(k);
      }
      return { meta: { changes: 0 } };
    }
    if (normalized.startsWith('SELECT nonce_hash FROM feedback_pow_nonces WHERE nonce_hash = ?1')) {
      return nonces.has(String(params[0])) ? { nonce_hash: String(params[0]) } : null;
    }
    if (normalized.startsWith('INSERT OR IGNORE INTO feedback_pow_nonces')) {
      const hash = String(params[0]);
      if (nonces.has(hash)) return { meta: { changes: 0 } };
      nonces.set(hash, Number(params[1]));
      return { meta: { changes: 1 } };
    }
    if (normalized.startsWith('SELECT bucket_key, count FROM feedback_rate_buckets WHERE bucket_key IN (?1, ?2)')) {
      const results = [];
      for (const k of [String(params[0]), String(params[1])]) {
        if (rateBuckets.has(k)) results.push({ bucket_key: k, count: rateBuckets.get(k).count });
      }
      return { results };
    }
    if (normalized.startsWith('INSERT INTO feedback_rate_buckets')) {
      const k = String(params[0]);
      rateBuckets.set(k, { count: (rateBuckets.get(k)?.count || 0) + 1, updated_at: Number(params[1]) });
      return { meta: { changes: 1 } };
    }
    if (normalized.startsWith('INSERT INTO feedback_assets ')) {
      const [asset_id, mime_type, byte_size, chunk_count, created_at, expires_at] = params;
      assets.set(String(asset_id), {
        asset_id: String(asset_id),
        mime_type: String(mime_type),
        byte_size: Number(byte_size),
        chunk_count: Number(chunk_count),
        created_at: Number(created_at),
        expires_at: Number(expires_at),
      });
      return { meta: { changes: 1 } };
    }
    if (normalized.startsWith('INSERT INTO feedback_asset_chunks ')) {
      const [asset_id, seq, data_b64] = params;
      const id = String(asset_id);
      if (!assetChunks.has(id)) assetChunks.set(id, new Map());
      assetChunks.get(id).set(Number(seq), String(data_b64));
      return { meta: { changes: 1 } };
    }
    if (normalized.startsWith('SELECT asset_id, mime_type, byte_size, chunk_count, expires_at FROM feedback_assets WHERE asset_id = ?1')) {
      return assets.get(String(params[0])) || null;
    }
    if (normalized.startsWith('SELECT seq, data_b64 FROM feedback_asset_chunks WHERE asset_id = ?1 ORDER BY seq ASC')) {
      const map = assetChunks.get(String(params[0]));
      if (!map) return { results: [] };
      return {
        results: [...map.entries()].sort((a, b) => a[0] - b[0]).map(([seq, data_b64]) => ({ seq, data_b64 })),
      };
    }
    if (normalized.startsWith('DELETE FROM feedback_asset_chunks WHERE asset_id IN (SELECT asset_id FROM feedback_assets WHERE expires_at <= ?1)')) {
      const nowSec = Number(params[0]);
      for (const [id, meta] of assets.entries()) {
        if (meta.expires_at <= nowSec) assetChunks.delete(id);
      }
      return { meta: { changes: 0 } };
    }
    if (normalized.startsWith('DELETE FROM feedback_assets WHERE expires_at <= ?1')) {
      const nowSec = Number(params[0]);
      for (const [id, meta] of assets.entries()) {
        if (meta.expires_at <= nowSec) assets.delete(id);
      }
      return { meta: { changes: 0 } };
    }
    if (normalized.startsWith('DELETE FROM feedback_asset_chunks WHERE asset_id = ?1')) {
      return { meta: { changes: assetChunks.delete(String(params[0])) ? 1 : 0 } };
    }
    if (normalized.startsWith('DELETE FROM feedback_assets WHERE asset_id = ?1')) {
      return { meta: { changes: assets.delete(String(params[0])) ? 1 : 0 } };
    }
    if (normalized.startsWith('SELECT sha256 FROM feedback_blocked_hashes WHERE sha256 = ?1')) {
      const row = blockedHashes.get(String(params[0]).toLowerCase());
      return row ? { sha256: row.sha256 } : null;
    }
    if (normalized.startsWith('INSERT OR REPLACE INTO feedback_blocked_hashes')) {
      const [sha256, reason, created_at] = params;
      const key = String(sha256).toLowerCase();
      blockedHashes.set(key, { sha256: key, reason: String(reason), created_at: Number(created_at) });
      return { meta: { changes: 1 } };
    }
    if (normalized.startsWith('INSERT OR IGNORE INTO feedback_issue_assets')) {
      const [issue_number, asset_id, sha256, created_at] = params;
      const key = `${Number(issue_number)}:${String(asset_id)}`;
      if (!issueAssets.has(key)) {
        issueAssets.set(key, {
          issue_number: Number(issue_number),
          asset_id: String(asset_id),
          sha256: String(sha256 || '').toLowerCase(),
          created_at: Number(created_at),
        });
        return { meta: { changes: 1 } };
      }
      return { meta: { changes: 0 } };
    }
    if (normalized.startsWith('SELECT asset_id, sha256 FROM feedback_issue_assets WHERE issue_number = ?1')) {
      const num = Number(params[0]);
      const results = [];
      for (const row of issueAssets.values()) {
        if (row.issue_number === num) results.push({ asset_id: row.asset_id, sha256: row.sha256 });
      }
      return { results };
    }
    if (normalized.startsWith('SELECT sha256 FROM feedback_issue_assets WHERE asset_id = ?1')) {
      const id = String(params[0]);
      for (const row of issueAssets.values()) {
        if (row.asset_id === id) return { sha256: row.sha256 };
      }
      return null;
    }
    if (normalized.startsWith('DELETE FROM feedback_issue_assets WHERE issue_number = ?1')) {
      const num = Number(params[0]);
      for (const [k, row] of issueAssets.entries()) {
        if (row.issue_number === num) issueAssets.delete(k);
      }
      return { meta: { changes: 1 } };
    }
    if (normalized.startsWith('DELETE FROM feedback_issue_assets WHERE asset_id = ?1')) {
      const id = String(params[0]);
      for (const [k, row] of issueAssets.entries()) {
        if (row.asset_id === id) issueAssets.delete(k);
      }
      return { meta: { changes: 1 } };
    }

    throw new Error(`Unhandled security mock D1 SQL: ${normalized}`);
  }

  return {
    tables: { nonces, rateBuckets, assets, assetChunks, blockedHashes, issueAssets },
    prepare(sql) {
      return {
        bind(...params) {
          return {
            _sql: sql,
            _params: params,
            async run() { return execStmt(sql, params); },
            async first() { return execStmt(sql, params); },
            async all() { return execStmt(sql, params); },
          };
        },
      };
    },
    async batch(stmts) {
      const out = [];
      for (const s of stmts) out.push(execStmt(s._sql, s._params));
      return out;
    },
  };
}

function solvePow(challenge) {
  for (let i = 0; i < 500000; i++) {
    const nonce = String(i);
    const hex = cryptoNode.createHash('sha256').update(`${challenge}:${nonce}`).digest('hex');
    if (hex.startsWith('0000')) return nonce;
  }
  throw new Error('Failed to solve PoW');
}

async function signWebhook(secret, rawBodyText) {
  const key = await crypto.subtle.importKey(
    'raw',
    new TextEncoder().encode(secret),
    { name: 'HMAC', hash: 'SHA-256' },
    false,
    ['sign']
  );
  const sig = new Uint8Array(await crypto.subtle.sign('HMAC', key, new TextEncoder().encode(rawBodyText)));
  return 'sha256=' + [...sig].map((b) => b.toString(16).padStart(2, '0')).join('');
}

// ── Tests ────────────────────────────────────────────────────────────────────

test('0003_feedback_security_guard.sql and media_security.js obey Zero-PII and Zero-Emoji contracts', () => {
  const sql = fs.readFileSync(
    path.join(__dirname, '..', 'migrations', '0003_feedback_security_guard.sql'),
    'utf8'
  );
  assert.ok(sql.includes('feedback_blocked_hashes'));
  assert.ok(sql.includes('feedback_issue_assets'));
  assert.ok(sql.includes('idx_feedback_issue_assets_sha256'));
  assert.equal(/\bip_addr|\bclient_ip\b|\bremote_ip\b|\bdevice_id\b|\buser_agent\b/i.test(sql), false);
  assert.equal(/\p{Extended_Pictographic}/u.test(sql), false);

  const secSrc = fs.readFileSync(path.join(__dirname, '..', 'src', 'media_security.js'), 'utf8');
  assert.equal(/cf-connecting-ip|x-forwarded-for|device[_-]?id/i.test(secSrc), false);
  assert.equal(/\p{Extended_Pictographic}/u.test(secSrc), false);
});

test('PNG sanitizer strips metadata losslessly while preserving exact pixels, blocks trailing polyglots and pixel bombs', () => {
  assert.equal(MAX_IMAGE_DIM, 8192);
  assert.equal(MAX_IMAGE_PIXELS, 33_554_432);
  assert.equal(MAX_ANIM_DIM, 4096);
  assert.equal(MAX_ANIM_PIXELS, 16_777_216);

  // 1. PNG with tEXt / zTXt / iTXt / eXIf / tIME / private chunk -> stripped cleanly, pixels 100% identical
  const dirtyPng = makeValidPng({
    width: 2,
    height: 2,
    extraChunks: [
      { type: 'sRGB', data: new Uint8Array([0]) },
      { type: 'tEXt', data: ascii('Author\0SecretName_GPS_Coords') },
      { type: 'zTXt', data: ascii('Comment\0\0compressed_secret') },
      { type: 'iTXt', data: ascii('XML:com.adobe.xmp\0\0\0\0\0<xmp>secret</xmp>') },
      { type: 'eXIf', data: ascii('Exif\0\0MM\0*') },
      { type: 'tIME', data: new Uint8Array([0x07, 0xEA, 12, 25, 10, 0, 0]) },
      { type: 'pRIV', data: ascii('hidden_private_payload') },
    ],
  });
  const res = validateAndSanitizeFeedbackMedia('image/png', dirtyPng);
  assert.equal(res.ok, true);
  assert.equal(res.width, 2);
  assert.equal(res.height, 2);
  assert.equal(res.isAnimated, false);
  assert.deepEqual(res.strippedChunks, ['tEXt', 'zTXt', 'iTXt', 'eXIf', 'tIME', 'pRIV']);
  const cleanText = new TextDecoder('latin1').decode(res.bytes);
  assert.equal(cleanText.includes('SecretName_GPS_Coords'), false);
  assert.equal(cleanText.includes('hidden_private_payload'), false);
  assert.equal(cleanText.includes('sRGB'), true);
  // Decoded pixel scanlines before & after sanitization must be bit-for-bit identical
  assert.deepEqual(extractPngIdatData(res.bytes), extractPngIdatData(dirtyPng));

  // 2. PNG + RAR / PNG + 1 trailing byte -> rejected as invalid_media_trailing_bytes
  const pngPlusRar = concatBytes(makeValidPng(), ascii('Rar!\x1A\x07\x00hidden_malware_archive'));
  assert.equal(validateAndSanitizeFeedbackMedia('image/png', pngPlusRar).error, 'invalid_media_trailing_bytes');
  const pngPlusOneByte = concatBytes(makeValidPng(), new Uint8Array([0x00]));
  assert.equal(validateAndSanitizeFeedbackMedia('image/png', pngPlusOneByte).error, 'invalid_media_trailing_bytes');

  // 3. Pixel bombs (65535x65535, >8192 single dim, >33MP total, APNG >4096)
  assert.equal(validateAndSanitizeFeedbackMedia('image/png', makeValidPng({ width: 65535, height: 65535 })).error, 'media_pixel_bomb');
  assert.equal(validateAndSanitizeFeedbackMedia('image/png', makeValidPng({ width: 8193, height: 10 })).error, 'media_pixel_bomb');
  assert.equal(validateAndSanitizeFeedbackMedia('image/png', makeValidPng({ width: 6000, height: 6000 })).error, 'media_pixel_bomb');

  const bigApng = makeValidPng({
    width: 4097,
    height: 100,
    extraChunks: [{ type: 'acTL', data: concatBytes(u32be(2), u32be(0)) }],
  });
  assert.equal(validateAndSanitizeFeedbackMedia('image/png', bigApng).error, 'media_pixel_bomb');

  const okApng = makeValidPng({
    width: 128,
    height: 128,
    extraChunks: [{ type: 'acTL', data: concatBytes(u32be(2), u32be(0)) }],
  });
  const okApngRes = validateAndSanitizeFeedbackMedia('image/png', okApng);
  assert.equal(okApngRes.ok, true);
  assert.equal(okApngRes.isAnimated, true);
  assert.equal(okApngRes.bytes, okApng);

  // APNG frame count cap (P2-CLD-3): acTL num_frames == 0 invalid, > MAX_ANIM_FRAMES rejected
  assert.equal(MAX_ANIM_FRAMES, 600);
  const zeroFrameApng = makeValidPng({
    width: 16,
    height: 16,
    extraChunks: [{ type: 'acTL', data: concatBytes(u32be(0), u32be(0)) }],
  });
  assert.equal(validateAndSanitizeFeedbackMedia('image/png', zeroFrameApng).error, 'invalid_media_structure');
  const hugeFrameApng = makeValidPng({
    width: 16,
    height: 16,
    extraChunks: [{ type: 'acTL', data: concatBytes(u32be(MAX_ANIM_FRAMES + 1), u32be(0)) }],
  });
  assert.equal(validateAndSanitizeFeedbackMedia('image/png', hugeFrameApng).error, 'media_too_many_frames');

  // 4. Malformed header / missing IEND
  const truncatedPng = makeValidPng().subarray(0, 40);
  assert.equal(validateAndSanitizeFeedbackMedia('image/png', truncatedPng).error, 'invalid_media_structure');
});

test('JPEG sanitizer strips APP1/APP3..15/COM, keeps ICC<=64KB & entropy stream, blocks trailing polyglots and pixel bombs', () => {
  const iccPayload = concatBytes(ascii('ICC_PROFILE\0'), new Uint8Array([1, 1, 0xAA, 0xBB, 0xCC]));
  const iccChunk40k = concatBytes(ascii('ICC_PROFILE\0'), new Uint8Array(40_000).fill(0x41));
  const nonIccApp2 = ascii('FPXR\0non_icc_app2_payload');
  const dirtyJpeg = makeValidJpeg({
    width: 320,
    height: 240,
    extraSegments: [
      makeJpegSegment(0xE1, ascii('Exif\0\0GPS_LAT_LON_SECRET')),
      makeJpegSegment(0xE2, iccPayload),
      makeJpegSegment(0xED, ascii('Photoshop 3.0_IPTC_SECRET')),
      makeJpegSegment(0xFE, ascii('Comment_Secret_Author')),
    ],
  });

  const res = validateAndSanitizeFeedbackMedia('image/jpeg', dirtyJpeg);
  assert.equal(res.ok, true);
  assert.equal(res.width, 320);
  assert.equal(res.height, 240);
  assert.deepEqual(res.strippedChunks, ['APP1', 'APP13', 'COM']);
  const outLatin1 = new TextDecoder('latin1').decode(res.bytes);
  assert.equal(outLatin1.includes('GPS_LAT_LON_SECRET'), false);
  assert.equal(outLatin1.includes('IPTC_SECRET'), false);
  assert.equal(outLatin1.includes('Comment_Secret_Author'), false);
  assert.equal(outLatin1.includes('ICC_PROFILE'), true);
  assert.equal(outLatin1.includes('JFIF'), true);
  // Output JPEG must itself pass re-validation cleanly with zero stripped chunks
  const recheck = validateAndSanitizeFeedbackMedia('image/jpeg', res.bytes);
  assert.equal(recheck.ok, true);
  assert.deepEqual(recheck.strippedChunks, []);
  assert.deepEqual(recheck.bytes, res.bytes);

  // Cumulative multi-segment APP2 ICC (>64KB) and non-ICC APP2 must be stripped
  const bigIccJpeg = makeValidJpeg({
    width: 64,
    height: 64,
    extraSegments: [
      makeJpegSegment(0xE2, iccChunk40k),
      makeJpegSegment(0xE2, iccChunk40k),
      makeJpegSegment(0xE2, nonIccApp2),
    ],
  });
  const bigIccRes = validateAndSanitizeFeedbackMedia('image/jpeg', bigIccJpeg);
  assert.equal(bigIccRes.ok, true);
  assert.deepEqual(bigIccRes.strippedChunks, ['APP2', 'APP2']);
  assert.equal(new TextDecoder('latin1').decode(bigIccRes.bytes).includes('non_icc_app2_payload'), false);

  // JPG + RAR trailing polyglot -> invalid_media_trailing_bytes
  const jpgPlusRar = concatBytes(makeValidJpeg(), ascii('Rar!\x1A\x07\x00evil'));
  assert.equal(validateAndSanitizeFeedbackMedia('image/jpeg', jpgPlusRar).error, 'invalid_media_trailing_bytes');

  // JPEG pixel bomb -> media_pixel_bomb
  const bombJpeg = makeValidJpeg({ width: 65535, height: 65535 });
  assert.equal(validateAndSanitizeFeedbackMedia('image/jpeg', bombJpeg).error, 'media_pixel_bomb');
});

test('WebP sanitizer enforces exact RIFF boundary, strips EXIF/XMP & clears VP8X flags, blocks polyglots and pixel bombs', () => {
  // 1. Static VP8 & VP8L
  const vp8Res = validateAndSanitizeFeedbackMedia('image/webp', makeWebpContainer([makeValidVp8Chunk(640, 480)]));
  assert.equal(vp8Res.ok, true);
  assert.equal(vp8Res.width, 640);
  assert.equal(vp8Res.height, 480);
  assert.equal(vp8Res.isAnimated, false);

  const vp8lRes = validateAndSanitizeFeedbackMedia('image/webp', makeWebpContainer([makeValidVp8lChunk(100, 50)]));
  assert.equal(vp8lRes.ok, true);
  assert.equal(vp8lRes.width, 100);
  assert.equal(vp8lRes.height, 50);

  // 2. VP8X with EXIF (bit 3 = 0x08) + XMP (bit 2 = 0x04) + Animation (bit 1 = 0x02) -> strips EXIF/XMP & clears bits 3 & 2 while keeping bit 1
  const vp8xPayload = concatBytes(
    new Uint8Array([0x08 | 0x04 | 0x02, 0, 0, 0]),
    u24le(320 - 1),
    u24le(240 - 1)
  );
  const animChunk = makeRiffChunk('ANIM', new Uint8Array([0, 0, 0, 0, 0, 0]));
  const anmfHeader = concatBytes(
    u24le(0), u24le(0), u24le(320 - 1), u24le(240 - 1), u24le(100), new Uint8Array([0])
  );
  const anmfChunk = makeRiffChunk('ANMF', concatBytes(anmfHeader, makeValidVp8lChunk(320, 240)));
  const dirtyWebp = makeWebpContainer([
    makeRiffChunk('VP8X', vp8xPayload),
    animChunk,
    anmfChunk,
    makeRiffChunk('EXIF', ascii('Exif_GPS_Secret')),
    makeRiffChunk('XMP ', ascii('<xmp>SecretAuthor</xmp>')),
  ]);

  const cleanWebp = validateAndSanitizeFeedbackMedia('image/webp', dirtyWebp);
  assert.equal(cleanWebp.ok, true);
  assert.equal(cleanWebp.isAnimated, true);
  assert.equal(cleanWebp.width, 320);
  assert.equal(cleanWebp.height, 240);
  assert.deepEqual(cleanWebp.strippedChunks, ['EXIF', 'XMP']);
  // Verify RIFF size updated accurately and VP8X flags cleared EXIF(0x08)/XMP(0x04) while keeping Animation(0x02)
  const newRiffSize = (cleanWebp.bytes[4] | (cleanWebp.bytes[5] << 8) | (cleanWebp.bytes[6] << 16) | (cleanWebp.bytes[7] << 24)) >>> 0;
  assert.equal(newRiffSize + 8, cleanWebp.bytes.length);
  assert.equal(cleanWebp.bytes[20] & 0x0C, 0);
  assert.equal(cleanWebp.bytes[20] & 0x02, 0x02);
  const webpText = new TextDecoder('latin1').decode(cleanWebp.bytes);
  assert.equal(webpText.includes('Exif_GPS_Secret'), false);
  assert.equal(webpText.includes('SecretAuthor'), false);
  // Clean WebP re-validates cleanly
  assert.equal(validateAndSanitizeFeedbackMedia('image/webp', cleanWebp.bytes).ok, true);

  // 3. WebP + RAR trailing bytes -> invalid_media_trailing_bytes
  const webpPlusRar = concatBytes(makeWebpContainer([makeValidVp8lChunk(16, 16)]), ascii('Rar!\x1A\x07\x00payload'));
  assert.equal(validateAndSanitizeFeedbackMedia('image/webp', webpPlusRar).error, 'invalid_media_trailing_bytes');

  // 4. WebP pixel bomb (animated > 4096)
  const bombVp8x = makeWebpContainer([
    makeRiffChunk('VP8X', concatBytes(new Uint8Array([0x02, 0, 0, 0]), u24le(5000 - 1), u24le(100 - 1))),
    makeValidVp8lChunk(16, 16),
  ]);
  assert.equal(validateAndSanitizeFeedbackMedia('image/webp', bombVp8x).error, 'media_pixel_bomb');
});

test('GIF sanitizer strips comments/unknown app extensions, enforces zero trailing 0x3B and animated dimension caps', () => {
  const commentExt = concatBytes(new Uint8Array([0x21, 0xFE, 12]), ascii('SecretAuthor'), new Uint8Array([0x00]));
  const netscapeExt = concatBytes(
    new Uint8Array([0x21, 0xFF, 11]),
    ascii('NETSCAPE2.0'),
    new Uint8Array([0x03, 0x01, 0x00, 0x00, 0x00])
  );
  const xmpExt = concatBytes(
    new Uint8Array([0x21, 0xFF, 11]),
    ascii('XMP DataXMP'),
    new Uint8Array([0x04]), ascii('evil'), new Uint8Array([0x00])
  );

  const dirtyGif = makeValidGif({ width: 64, height: 64, extraExtensions: [netscapeExt, commentExt, xmpExt] });
  const res = validateAndSanitizeFeedbackMedia('image/gif', dirtyGif);
  assert.equal(res.ok, true);
  assert.equal(res.width, 64);
  assert.equal(res.height, 64);
  assert.equal(res.isAnimated, true);
  assert.deepEqual(res.strippedChunks, ['GIF_COMMENT', 'GIF_APP_EXT']);
  const gifText = new TextDecoder('latin1').decode(res.bytes);
  assert.equal(gifText.includes('SecretAuthor'), false);
  assert.equal(gifText.includes('XMP DataXMP'), false);
  assert.equal(gifText.includes('NETSCAPE2.0'), true);
  assert.equal(res.bytes[res.bytes.length - 1], 0x3B);

  // GIF + RAR trailing polyglot -> invalid_media_trailing_bytes
  const gifPlusRar = concatBytes(makeValidGif(), ascii('PK\x03\x04zip_inside_gif'));
  assert.equal(validateAndSanitizeFeedbackMedia('image/gif', gifPlusRar).error, 'invalid_media_trailing_bytes');

  // GIF pixel bomb (>4096)
  assert.equal(validateAndSanitizeFeedbackMedia('image/gif', makeValidGif({ width: 4097, height: 10 })).error, 'media_pixel_bomb');

  // GIF frame count cap (> MAX_ANIM_FRAMES = 600)
  const gifFrame = new Uint8Array([0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0x00, 0x02, 0x02, 0x44, 0x01, 0x00]);
  const gifHeaderOnly = concatBytes(
    ascii('GIF89a'),
    u16le(2),
    u16le(2),
    new Uint8Array([0x80, 0x00, 0x00, 0, 0, 0, 255, 255, 255])
  );
  const gif601Frames = concatBytes(
    gifHeaderOnly,
    ...Array.from({ length: MAX_ANIM_FRAMES + 1 }, () => gifFrame),
    new Uint8Array([0x3B])
  );
  assert.equal(validateAndSanitizeFeedbackMedia('image/gif', gif601Frames).error, 'media_too_many_frames');

  // Clean GIF returns original buffer reference (zero-copy optimization)
  const cleanGif = makeValidGif({ width: 8, height: 8 });
  const cleanGifRes = validateAndSanitizeFeedbackMedia('image/gif', cleanGif);
  assert.equal(cleanGifRes.ok, true);
  assert.equal(cleanGifRes.bytes, cleanGif);
});

test('MP4 validator enforces ISO BMFF box chain, largesize, metadata cap, meta/udta stripping, archive scan and zero trailing bytes', () => {
  // 1. Valid standard & 64-bit largesize MP4 (zero-copy when unmodified)
  const cleanMp4 = makeValidMp4();
  const cleanMp4Res = validateAndSanitizeFeedbackMedia('video/mp4', cleanMp4);
  assert.equal(cleanMp4Res.ok, true);
  assert.equal(cleanMp4Res.bytes, cleanMp4);
  const largeMdatMp4 = concatBytes(
    makeMp4Box('ftyp', concatBytes(ascii('isom'), u32be(0))),
    makeMp4Box('moov', new Uint8Array(16).fill(1)),
    makeMp4Box('mdat', new Uint8Array(32).fill(2), true)
  );
  assert.equal(validateAndSanitizeFeedbackMedia('video/mp4', largeMdatMp4).ok, true);

  // 1b. Strip meta and udta metadata boxes cleanly keeping valid box chain and 0 trailing bytes
  const dirtyMp4 = makeValidMp4([
    makeMp4Box('meta', ascii('GPS_LatLon_Secret_Meta')),
    makeMp4Box('udta', ascii('UserData_Author_Secret')),
  ]);
  const strippedMp4Res = validateAndSanitizeFeedbackMedia('video/mp4', dirtyMp4);
  assert.equal(strippedMp4Res.ok, true);
  assert.deepEqual(strippedMp4Res.strippedChunks, ['meta', 'udta']);
  const strippedMp4Text = new TextDecoder('latin1').decode(strippedMp4Res.bytes);
  assert.equal(strippedMp4Text.includes('GPS_LatLon_Secret_Meta'), false);
  assert.equal(strippedMp4Text.includes('UserData_Author_Secret'), false);
  assert.equal(strippedMp4Res.bytes.length, cleanMp4.length);
  const recheckMp4 = validateAndSanitizeFeedbackMedia('video/mp4', strippedMp4Res.bytes);
  assert.equal(recheckMp4.ok, true);
  assert.deepEqual(recheckMp4.strippedChunks, []);

  // 2. MP4 + RAR / MP4 + EXE trailing polyglot -> invalid_media_trailing_bytes
  const mp4PlusRar = concatBytes(makeValidMp4(), ascii('Rar!\x1A\x07\x00hidden_archive'));
  assert.equal(validateAndSanitizeFeedbackMedia('video/mp4', mp4PlusRar).error, 'invalid_media_trailing_bytes');
  const mp4PlusShortTail = concatBytes(makeValidMp4(), new Uint8Array([0x4D, 0x5A, 0x90]));
  assert.equal(validateAndSanitizeFeedbackMedia('video/mp4', mp4PlusShortTail).error, 'invalid_media_trailing_bytes');

  // 3. Disallow size == 0 box that swallows trailing bytes
  const zeroSizeMdat = concatBytes(
    makeMp4Box('ftyp', concatBytes(ascii('isom'), u32be(0))),
    makeMp4Box('moov', new Uint8Array(16)),
    u32be(0), ascii('mdat'), new Uint8Array(32)
  );
  assert.equal(validateAndSanitizeFeedbackMedia('video/mp4', zeroSizeMdat).error, 'invalid_media_structure');

  // 4. Reject embedded archive signatures hidden inside free/meta/moov boxes
  const archiveInFree = makeValidMp4([makeMp4Box('free', concatBytes(new Uint8Array(8), ascii('PK\x03\x04hidden_zip')))]);
  assert.equal(validateAndSanitizeFeedbackMedia('video/mp4', archiveInFree).error, 'invalid_media_embedded_archive');

  // 5. Reject oversized free/skip/meta metadata > 256 KB
  const hugeFree = makeValidMp4([makeMp4Box('free', new Uint8Array(260 * 1024))]);
  assert.equal(validateAndSanitizeFeedbackMedia('video/mp4', hugeFree).error, 'invalid_media_structure');

  // 6. Reject missing moov or non-whitelisted top-level box
  const missingMoov = concatBytes(makeMp4Box('ftyp', ascii('isom\0\0\0\0')), makeMp4Box('mdat', new Uint8Array(16)));
  assert.equal(validateAndSanitizeFeedbackMedia('video/mp4', missingMoov).error, 'invalid_media_structure');
  const unknownBox = makeValidMp4([makeMp4Box('evil', new Uint8Array(16))]);
  assert.equal(validateAndSanitizeFeedbackMedia('video/mp4', unknownBox).error, 'invalid_media_structure');
});

test('WebM validator requires DocType=="webm", Info+Tracks+Cluster, strips Attachments/Tags to Void, and blocks archives/PE/ELF across full stream', () => {
  // 1. Valid fixed-size & streaming unknown-size WebM (including compressed stream with Mach-O-like 4-byte patterns)
  assert.equal(validateAndSanitizeFeedbackMedia('video/webm', makeEbmlWebm()).ok, true);
  assert.equal(validateAndSanitizeFeedbackMedia('video/webm', makeEbmlWebm({ unknownSegmentSize: true })).ok, true);
  const machoLookalikeStream = concatBytes(
    new Uint8Array([0xE7, 0x81, 0x00]),
    new Uint8Array([0xFE, 0xED, 0xFA, 0xCE, 0xCF, 0xFA, 0xED, 0xFE, 0xCA, 0xFE, 0xBA, 0xBE]),
    new Uint8Array([0x4D, 0x5A, 0x00, 0x00]), // bare MZ without valid e_lfanew->PE\0\0
    new Uint8Array([0x7F, 0x45, 0x4C, 0x46, 0x01, 0x01, 0x00, 0x00, 0, 0, 0, 0, 0, 0, 0, 0]) // invalid EI_VERSION=0
  );
  assert.equal(containsExecutableMagic(machoLookalikeStream), false);
  assert.equal(validateAndSanitizeFeedbackMedia('video/webm', makeEbmlWebm({ clusterPayload: machoLookalikeStream })).ok, true);

  // 2. Reject MKV ("matroska") masquerading as WebM
  const mkvSpoof = makeEbmlWebm({ docType: 'matroska' });
  assert.equal(validateAndSanitizeFeedbackMedia('video/webm', mkvSpoof).error, 'invalid_media_structure');

  // 3. Reject WebM missing Info, Tracks, or Cluster (both known-length and unknown-length)
  assert.equal(validateAndSanitizeFeedbackMedia('video/webm', makeEbmlWebm({ includeInfo: false })).error, 'invalid_media_structure');
  assert.equal(validateAndSanitizeFeedbackMedia('video/webm', makeEbmlWebm({ includeTracks: false })).error, 'invalid_media_structure');
  assert.equal(validateAndSanitizeFeedbackMedia('video/webm', makeEbmlWebm({ includeCluster: false })).error, 'invalid_media_structure');
  assert.equal(validateAndSanitizeFeedbackMedia('video/webm', makeEbmlWebm({ unknownSegmentSize: true, includeInfo: false })).error, 'invalid_media_structure');
  assert.equal(validateAndSanitizeFeedbackMedia('video/webm', makeEbmlWebm({ unknownSegmentSize: true, includeTracks: false })).error, 'invalid_media_structure');

  // 4. Reject non-whitelisted Segment child element in known-length WebM
  const rogueChild = makeEbmlElement([0x42, 0x86], new Uint8Array([0x01]));
  assert.equal(validateAndSanitizeFeedbackMedia('video/webm', makeEbmlWebm({ extraElements: [rogueChild] })).error, 'invalid_media_structure');

  // 5. Strip Attachments (0x1941A469) & Tags (0x1254C367) in-place to EBML Void (0xEC) with zero offset shift
  const attachmentsElem = makeEbmlElement([0x19, 0x41, 0xA4, 0x69], ascii('AttachedFile_Secret_Filename.txt'));
  const tagsElem = makeEbmlElement([0x12, 0x54, 0xC3, 0x67], new Uint8Array(200).fill(0x54)); // >128B tests multi-byte Void VINT
  const cuesElem = makeEbmlElement([0x1C, 0x53, 0xBB, 0x6B], new Uint8Array([0xBB, 0x82, 0x00, 0x00]));
  const dirtyWebm = makeEbmlWebm({ extraElements: [attachmentsElem, tagsElem, cuesElem] });
  const cuesOffsetBefore = dirtyWebm.indexOf(0x1C);
  const stripRes = validateAndSanitizeFeedbackMedia('video/webm', dirtyWebm);
  assert.equal(stripRes.ok, true);
  assert.deepEqual(stripRes.strippedChunks, ['Attachments', 'Tags']);
  assert.equal(stripRes.bytes.length, dirtyWebm.length);
  assert.equal(stripRes.bytes.indexOf(0x1C), cuesOffsetBefore);
  assert.equal(new TextDecoder('latin1').decode(stripRes.bytes).includes('Secret_Filename'), false);
  // Stripped output must re-validate cleanly with zero strippedChunks
  const recheckWebm = validateAndSanitizeFeedbackMedia('video/webm', stripRes.bytes);
  assert.equal(recheckWebm.ok, true);
  assert.deepEqual(recheckWebm.strippedChunks, []);
  assert.deepEqual(recheckWebm.bytes, stripRes.bytes);

  // 6. Reject known-length WebM carrying embedded ZIP / RAR / 7z / PE / ELF inside Cluster
  for (const evilPayload of [
    concatBytes(new Uint8Array([0xE7, 0x81, 0x00]), ascii('PK\x03\x04embedded_zip')),
    concatBytes(new Uint8Array([0xE7, 0x81, 0x00]), ascii('Rar!\x1A\x07\x00embedded_rar')),
    concatBytes(new Uint8Array([0xE7, 0x81, 0x00]), new Uint8Array([0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C])),
    concatBytes(new Uint8Array([0xE7, 0x81, 0x00]), makeMinimalPeBytes()),
    concatBytes(new Uint8Array([0xE7, 0x81, 0x00]), makeMinimalElfBytes()),
  ]) {
    const evilKnownWebm = makeEbmlWebm({ clusterPayload: evilPayload });
    assert.equal(validateAndSanitizeFeedbackMedia('video/webm', evilKnownWebm).error, 'invalid_media_embedded_archive');
  }

  // 7. Reject unknown-length Cluster stream (>64KB) carrying embedded archive, PE, ELF, or second EBML header early in stream
  for (const earlyStreamEvil of [
    ascii('PK\x03\x04early_stream_zip'),
    makeMinimalPeBytes(),
    makeMinimalElfBytes(),
    new Uint8Array([0x1A, 0x45, 0xDF, 0xA3, 0x81, 0x00]),
  ]) {
    const largeStreamPayload = concatBytes(
      new Uint8Array([0xE7, 0x81, 0x00]),
      earlyStreamEvil,
      new Uint8Array(80 * 1024).fill(0x22)
    );
    const evilStreamWebm = makeEbmlWebm({
      unknownSegmentSize: true,
      unknownClusterSize: true,
      clusterPayload: largeStreamPayload,
    });
    assert.equal(validateAndSanitizeFeedbackMedia('video/webm', evilStreamWebm).error, 'invalid_media_trailing_bytes');
  }

  // 8. Reject fixed-size WebM with trailing bytes
  const webmTrailing = makeEbmlWebm({ trailing: ascii('Rar!\x1A\x07\x00') });
  assert.equal(validateAndSanitizeFeedbackMedia('video/webm', webmTrailing).error, 'invalid_media_trailing_bytes');

  // 9. Reject unknown-size streaming WebM with trailing archive or malformed second top-level element
  const streamWithZip = makeEbmlWebm({ unknownSegmentSize: true, trailing: ascii('PK\x03\x04zip_payload') });
  assert.equal(validateAndSanitizeFeedbackMedia('video/webm', streamWithZip).error, 'invalid_media_trailing_bytes');

  const streamWithSecondEbml = makeEbmlWebm({
    unknownSegmentSize: true,
    trailing: new Uint8Array([0x1A, 0x45, 0xDF, 0xA3, 0x81, 0x00]),
  });
  assert.equal(validateAndSanitizeFeedbackMedia('video/webm', streamWithSecondEbml).error, 'invalid_media_trailing_bytes');

  // 10. Unknown-size Cluster followed by Attachments/Tags and a second Cluster in unknown-length Segment:
  //     must walk Cluster children, resume Segment loop, strip Attachments/Tags to Void, and allow second Cluster
  const unknownClusterPayload = concatBytes(
    new Uint8Array([0xE7, 0x81, 0x00]), // Timecode=0
    new Uint8Array([0xA3, 0x84, 0x81, 0x00, 0x00, 0x80]) // SimpleBlock
  );
  const secondCluster = makeEbmlElement([0x1F, 0x43, 0xB6, 0x75], new Uint8Array([0xE7, 0x81, 0x10]));
  const streamUnknownClusterWithTrailingMeta = makeEbmlWebm({
    unknownSegmentSize: true,
    unknownClusterSize: true,
    clusterPayload: unknownClusterPayload,
    trailing: concatBytes(
      makeEbmlElement([0x19, 0x41, 0xA4, 0x69], ascii('StreamAttachment_Secret')),
      makeEbmlElement([0x12, 0x54, 0xC3, 0x67], ascii('StreamTag_Secret')),
      secondCluster
    ),
  });
  const streamStripRes = validateAndSanitizeFeedbackMedia('video/webm', streamUnknownClusterWithTrailingMeta);
  assert.equal(streamStripRes.ok, true);
  assert.deepEqual(streamStripRes.strippedChunks, ['Attachments', 'Tags']);
  assert.equal(streamStripRes.bytes.length, streamUnknownClusterWithTrailingMeta.length);
  assert.equal(new TextDecoder('latin1').decode(streamStripRes.bytes).includes('StreamAttachment_Secret'), false);
  assert.equal(new TextDecoder('latin1').decode(streamStripRes.bytes).includes('StreamTag_Secret'), false);
  const streamRecheck = validateAndSanitizeFeedbackMedia('video/webm', streamStripRes.bytes);
  assert.equal(streamRecheck.ok, true);
  assert.deepEqual(streamRecheck.strippedChunks, []);

  // 11. Unknown-size Cluster followed by rogue non-Cluster element (0x4286) must be rejected with invalid_media_structure
  const streamUnknownClusterWithRogue = makeEbmlWebm({
    unknownSegmentSize: true,
    unknownClusterSize: true,
    clusterPayload: unknownClusterPayload,
    trailing: makeEbmlElement([0x42, 0x86], new Uint8Array([0x01])),
  });
  assert.equal(validateAndSanitizeFeedbackMedia('video/webm', streamUnknownClusterWithRogue).error, 'invalid_media_structure');

  // 12. Unknown-size Cluster inside a known-length Segment must be rejected with invalid_media_structure
  const knownSegUnknownCluster = makeEbmlWebm({
    unknownSegmentSize: false,
    unknownClusterSize: true,
    clusterPayload: unknownClusterPayload,
  });
  assert.equal(validateAndSanitizeFeedbackMedia('video/webm', knownSegUnknownCluster).error, 'invalid_media_structure');
});

test('FEEDBACK_ASSET_ORIGIN enforces strict bidirectional host isolation, 308 redirect from API host, and sanitized D1 storage', async () => {
  // 1. Origin resolver validation & fallback
  assert.deepEqual(resolveFeedbackAssetOrigin('https://feedback-media.tools3000.org/'), {
    origin: 'https://feedback-media.tools3000.org',
    hostname: 'feedback-media.tools3000.org',
  });
  assert.equal(resolveFeedbackAssetOrigin('http://feedback-media.tools3000.org'), null);
  assert.equal(resolveFeedbackAssetOrigin('https://feedback-media.tools3000.org/subpath'), null);
  assert.equal(resolveFeedbackAssetOrigin('https://user:pass@feedback-media.tools3000.org'), null);
  assert.equal(resolveFeedbackAssetOrigin(''), null);
  assert.equal(getFeedbackMediaBaseOrigin({}), 'https://api.tools3000.org');
  assert.equal(
    getFeedbackMediaBaseOrigin({ FEEDBACK_ASSET_ORIGIN: 'https://feedback-media.tools3000.org' }),
    'https://feedback-media.tools3000.org'
  );

  // 2. Submit feedback with dirty PNG (containing tEXt secret) + MP4 + diagnostic log while FEEDBACK_ASSET_ORIGIN is enabled
  const db = createSecurityMockD1();
  const pending = [];
  const ctx = { waitUntil(p) { pending.push(p); } };
  const nowSec = Math.floor(Date.now() / 1000);
  const env = {
    STATS_DB: db,
    FEEDBACK_GITHUB_TOKEN: 'ghp_sandbox_test_token',
    FEEDBACK_ASSET_ORIGIN: 'https://feedback-media.tools3000.org',
    STATS_TOKEN: 'stats-secret',
  };

  const dirtyPng = makeValidPng({
    width: 4,
    height: 4,
    extraChunks: [{ type: 'tEXt', data: ascii('Secret\0MUST_NOT_HIT_D1') }],
  });
  const validMp4 = makeValidMp4();

  let capturedIssueBody = '';
  const origFetch = globalThis.fetch;
  try {
    globalThis.fetch = async (_url, init) => {
      capturedIssueBody = JSON.parse(String(init?.body || '{}')).body || '';
      return new Response(JSON.stringify({
        number: 601,
        html_url: 'https://github.com/yuan278501381/Tools3000/issues/601',
      }), { status: 201, headers: { 'content-type': 'application/json' } });
    };

    const ch = `t3k-${nowSec}`;
    const nc = await solvePow(ch);
    const submitResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/feedback', {
        method: 'POST',
        headers: {
          'content-type': 'application/json',
          'x-tools3000-pow-challenge': ch,
          'x-tools3000-pow-nonce': nc,
        },
        body: JSON.stringify({
          type: 'bug',
          title: 'Sandbox origin isolation verification',
          description: 'Testing isolated media origin',
          redactedMainLog: '[info] sample diagnostic line',
          attachments: [
            { name: 'dirty.png', kind: 'image', dataUri: `data:image/png;base64,${Buffer.from(dirtyPng).toString('base64')}` },
            { name: 'clip.mp4', kind: 'clip', durationSec: 3.0, dataUri: `data:video/mp4;base64,${Buffer.from(validMp4).toString('base64')}` },
          ],
        }),
      }),
      env,
      ctx
    );
    assert.equal(submitResp.status, 201);
  } finally {
    globalThis.fetch = origFetch;
  }
  await Promise.all(pending);

  // All generated Markdown links (PNG, MP4 asset, MP4 watch, diagnostic log) MUST point to FEEDBACK_ASSET_ORIGIN
  assert.equal(capturedIssueBody.includes('https://api.tools3000.org/v1/feedback/'), false);
  const assetLinks = [...capturedIssueBody.matchAll(/https:\/\/feedback-media\.tools3000\.org\/v1\/feedback\/asset\/([a-f0-9]{32})/g)];
  const watchLinks = [...capturedIssueBody.matchAll(/https:\/\/feedback-media\.tools3000\.org\/v1\/feedback\/watch\/([a-f0-9]{32})/g)];
  const uniqueAssetIds = [...new Set(assetLinks.map((m) => m[1]))];
  assert.equal(uniqueAssetIds.length, 3); // 1 PNG + 1 MP4 + 1 diagnostic log
  assert.equal(watchLinks.length, 1);

  const pngAssetId = uniqueAssetIds[0];
  const mp4AssetId = watchLinks[0][1];

  // 3. Sandbox host serves /v1/feedback/asset/* and /v1/feedback/watch/* cleanly, and persisted PNG has zero unstripped metadata
  const sandboxPngResp = await worker.fetch(
    new Request(`https://feedback-media.tools3000.org/v1/feedback/asset/${pngAssetId}`),
    env,
    ctx
  );
  assert.equal(sandboxPngResp.status, 200);
  assert.equal(sandboxPngResp.headers.get('x-content-type-options'), 'nosniff');
  assert.equal(sandboxPngResp.headers.get('referrer-policy'), 'no-referrer');
  const storedPngBytes = new Uint8Array(await sandboxPngResp.arrayBuffer());
  assert.equal(new TextDecoder('latin1').decode(storedPngBytes).includes('MUST_NOT_HIT_D1'), false);
  assert.deepEqual(extractPngIdatData(storedPngBytes), extractPngIdatData(dirtyPng));

  const sandboxWatchResp = await worker.fetch(
    new Request(`https://feedback-media.tools3000.org/v1/feedback/watch/${mp4AssetId}`),
    env,
    ctx
  );
  assert.equal(sandboxWatchResp.status, 200);
  assert.equal(sandboxWatchResp.headers.get('content-type'), 'text/html; charset=utf-8');

  // 4. Sandbox host MUST return 404 on ALL API, telemetry, feedback submit, and admin routes
  for (const [method, blockedPath] of [
    ['GET', '/'],
    ['GET', '/v1/health'],
    ['GET', '/v1/latest'],
    ['GET', '/v1/stats?token=stats-secret'],
    ['GET', '/v1/public-stats'],
    ['GET', '/v1/env?m=1&dpi=100&ram=16&th=dark&adm=0'],
    ['POST', '/v1/feedback'],
    ['GET', '/v1/feedback/status?ids=601'],
    ['POST', '/v1/feedback/admin/purge'],
    ['POST', '/v1/feedback/webhook/github'],
  ]) {
    const blockedResp = await worker.fetch(
      new Request(`https://feedback-media.tools3000.org${blockedPath}`, { method }),
      env,
      ctx
    );
    assert.equal(blockedResp.status, 404, `Sandbox host must block ${method} ${blockedPath} with 404`);
  }

  // 5. Primary API host MUST 308 Permanent Redirect /v1/feedback/asset/* & /v1/feedback/watch/* to FEEDBACK_ASSET_ORIGIN
  const redirectAssetResp = await worker.fetch(
    new Request(`https://api.tools3000.org/v1/feedback/asset/${pngAssetId}?download=1`),
    env,
    ctx
  );
  assert.equal(redirectAssetResp.status, 308);
  assert.equal(
    redirectAssetResp.headers.get('location'),
    `https://feedback-media.tools3000.org/v1/feedback/asset/${pngAssetId}?download=1`
  );
  assert.equal(redirectAssetResp.headers.get('referrer-policy'), 'no-referrer');
  assert.equal(redirectAssetResp.headers.get('x-content-type-options'), 'nosniff');

  const redirectWatchResp = await worker.fetch(
    new Request(`https://api.tools3000.org/v1/feedback/watch/${mp4AssetId}`),
    env,
    ctx
  );
  assert.equal(redirectWatchResp.status, 308);
  assert.equal(
    redirectWatchResp.headers.get('location'),
    `https://feedback-media.tools3000.org/v1/feedback/watch/${mp4AssetId}`
  );
  assert.equal(redirectWatchResp.headers.get('referrer-policy'), 'no-referrer');
  assert.equal(redirectWatchResp.headers.get('x-content-type-options'), 'nosniff');
});

test('SHA-256 blacklist, legacy DB fallback, admin purge, and GitHub Webhook HMAC cleanup work end-to-end', async () => {
  const nowSec = Math.floor(Date.now() / 1000);
  const origFetch = globalThis.fetch;

  // 1. Legacy D1 without 0003 migration degrades gracefully without crashing feedback submission
  const legacyDb = createSecurityMockD1({ enable0003Tables: false });
  try {
    globalThis.fetch = async () => new Response(JSON.stringify({
      number: 700,
      html_url: 'https://github.com/yuan278501381/Tools3000/issues/700',
    }), { status: 201, headers: { 'content-type': 'application/json' } });

    const chLegacy = `t3k-${nowSec - 10}`;
    const ncLegacy = await solvePow(chLegacy);
    const legacyResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/feedback', {
        method: 'POST',
        headers: {
          'content-type': 'application/json',
          'x-tools3000-pow-challenge': chLegacy,
          'x-tools3000-pow-nonce': ncLegacy,
        },
        body: JSON.stringify({
          type: 'bug',
          title: 'Legacy DB without 0003 tables still succeeds',
          attachments: [
            { name: 'ok.png', dataUri: `data:image/png;base64,${Buffer.from(makeValidPng()).toString('base64')}` },
          ],
        }),
      }),
      { STATS_DB: legacyDb, FEEDBACK_GITHUB_TOKEN: 'ghp_test_token' },
      { waitUntil() {} }
    );
    assert.equal(legacyResp.status, 201);
  } finally {
    globalThis.fetch = origFetch;
  }

  // 2. Full 0003 flow: submit -> record issue_assets -> admin purge + blockHashes -> re-upload blocked with 403 even with modified tEXt metadata!
  const db = createSecurityMockD1({ enable0003Tables: true });
  const env = {
    STATS_DB: db,
    FEEDBACK_GITHUB_TOKEN: 'ghp_test_token',
    FEEDBACK_ADMIN_TOKEN: 'super-secret-admin-token',
    FEEDBACK_GITHUB_WEBHOOK_SECRET: 'super-secret-webhook-hmac',
  };
  const ctx = { waitUntil() {} };

  const maliciousPngA = makeValidPng({
    width: 8,
    height: 8,
    extraChunks: [{ type: 'tEXt', data: ascii('Nonce\0Attempt1') }],
  });
  const maliciousPngB = makeValidPng({
    width: 8,
    height: 8,
    extraChunks: [{ type: 'tEXt', data: ascii('Nonce\0Attempt2_BypassTry') }],
  });
  const expectedCleanSha = await sha256HexBytes(validateAndSanitizeFeedbackMedia('image/png', maliciousPngA).bytes);

  let issueCounter = 700;
  const submitSample = async (pngBytes, titleSuffix) => {
    issueCounter += 1;
    const assigned = issueCounter;
    globalThis.fetch = async () => new Response(JSON.stringify({
      number: assigned,
      html_url: `https://github.com/yuan278501381/Tools3000/issues/${assigned}`,
    }), { status: 201, headers: { 'content-type': 'application/json' } });

    const ch = `t3k-${nowSec - (assigned - 700)}`;
    const nc = await solvePow(ch);
    return await worker.fetch(
      new Request('https://api.tools3000.org/v1/feedback', {
        method: 'POST',
        headers: {
          'content-type': 'application/json',
          'x-tools3000-pow-challenge': ch,
          'x-tools3000-pow-nonce': nc,
        },
        body: JSON.stringify({
          type: 'bug',
          title: `Feedback ${titleSuffix}`,
          redactedMainLog: `[info] log for ${titleSuffix}`,
          attachments: [
            { name: 'sample.png', dataUri: `data:image/png;base64,${Buffer.from(pngBytes).toString('base64')}` },
          ],
        }),
      }),
      env,
      ctx
    );
  };

  try {
    // Issue #701 submitted -> records both PNG and diagnostic log in feedback_issue_assets
    const r701 = await submitSample(maliciousPngA, '701');
    assert.equal(r701.status, 201);
    const linked701 = [...db.tables.issueAssets.values()].filter((r) => r.issue_number === 701);
    assert.equal(linked701.length, 2);
    assert.ok(linked701.some((r) => r.sha256 === expectedCleanSha));

    // Admin purge auth guards: missing secret -> 503, wrong bearer -> 401, invalid body -> 400
    const noSecretPurge = await worker.fetch(
      new Request('https://api.tools3000.org/v1/feedback/admin/purge', {
        method: 'POST',
        headers: { 'content-type': 'application/json', authorization: 'Bearer x' },
        body: JSON.stringify({ issueNumber: 701 }),
      }),
      { STATS_DB: db },
      ctx
    );
    assert.equal(noSecretPurge.status, 503);

    const badAuthPurge = await worker.fetch(
      new Request('https://api.tools3000.org/v1/feedback/admin/purge', {
        method: 'POST',
        headers: { 'content-type': 'application/json', authorization: 'Bearer wrong-token' },
        body: JSON.stringify({ issueNumber: 701 }),
      }),
      env,
      ctx
    );
    assert.equal(badAuthPurge.status, 401);

    const badTargetPurge = await worker.fetch(
      new Request('https://api.tools3000.org/v1/feedback/admin/purge', {
        method: 'POST',
        headers: { 'content-type': 'application/json', authorization: `Bearer ${env.FEEDBACK_ADMIN_TOKEN}` },
        body: JSON.stringify({}),
      }),
      env,
      ctx
    );
    assert.equal(badTargetPurge.status, 400);

    // Authorized admin purge for issue #701 with blockHashes: true
    const purge701 = await worker.fetch(
      new Request('https://api.tools3000.org/v1/feedback/admin/purge', {
        method: 'POST',
        headers: { 'content-type': 'application/json', authorization: `Bearer ${env.FEEDBACK_ADMIN_TOKEN}` },
        body: JSON.stringify({ issueNumber: 701, blockHashes: true, reason: 'confirmed_malware' }),
      }),
      env,
      ctx
    );
    assert.equal(purge701.status, 200);
    const purgeJson = await purge701.json();
    assert.equal(purgeJson.ok, true);
    assert.equal(purgeJson.deletedAssets, 2);
    assert.equal(purgeJson.blockedHashes, 2);
    assert.equal(db.tables.assets.size, 0);
    assert.equal(db.tables.assetChunks.size, 0);
    assert.equal(db.tables.issueAssets.size, 0);
    assert.equal(db.tables.blockedHashes.has(expectedCleanSha), true);

    // Re-uploading the exact same image with altered tEXt chunk still yields identical sanitized SHA-256 -> 403 asset_hash_blocked!
    const blockedRetry = await submitSample(maliciousPngB, '702_bypass_attempt');
    assert.equal(blockedRetry.status, 403);
    assert.deepEqual(await blockedRetry.json(), { ok: false, error: 'asset_hash_blocked' });
    assert.equal(db.tables.assets.size, 0);

    // 3. GitHub Webhook HMAC-SHA256 verification & auto-cleanup
    const anotherPng = makeValidPng({ width: 12, height: 12 });
    const anotherCleanSha = await sha256HexBytes(validateAndSanitizeFeedbackMedia('image/png', anotherPng).bytes);
    const r703 = await submitSample(anotherPng, '703');
    assert.equal(r703.status, 201);
    const issue703Num = (await r703.json()).issueNumber;

    // Missing webhook secret -> 503
    const noWebhookSecret = await worker.fetch(
      new Request('https://api.tools3000.org/v1/feedback/webhook/github', { method: 'POST', body: '{}' }),
      { STATS_DB: db },
      ctx
    );
    assert.equal(noWebhookSecret.status, 503);

    // Invalid HMAC signature -> 401
    const badSigPayload = JSON.stringify({ action: 'deleted', issue: { number: issue703Num } });
    const badSigResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/feedback/webhook/github', {
        method: 'POST',
        headers: {
          'content-type': 'application/json',
          'x-github-event': 'issues',
          'x-hub-signature-256': 'sha256=' + '0'.repeat(64),
        },
        body: badSigPayload,
      }),
      env,
      ctx
    );
    assert.equal(badSigResp.status, 401);
    assert.deepEqual(await badSigResp.json(), { ok: false, error: 'invalid_signature' });

    // Valid signature helper sanity check
    const goodSig = await signWebhook(env.FEEDBACK_GITHUB_WEBHOOK_SECRET, badSigPayload);
    assert.equal(
      await verifyGitHubWebhookSignature(env.FEEDBACK_GITHUB_WEBHOOK_SECRET, new TextEncoder().encode(badSigPayload), goodSig),
      true
    );
    assert.equal(
      await verifyGitHubWebhookSignature(env.FEEDBACK_GITHUB_WEBHOOK_SECRET, new TextEncoder().encode(badSigPayload + ' '), goodSig),
      false
    );

    // Benign label ("enhancement") is ignored and preserves assets
    const benignBody = JSON.stringify({
      action: 'labeled',
      label: { name: 'enhancement' },
      issue: { number: issue703Num },
      repository: { full_name: 'yuan278501381/Tools3000' },
    });
    const benignResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/feedback/webhook/github', {
        method: 'POST',
        headers: {
          'content-type': 'application/json',
          'x-github-event': 'issues',
          'x-hub-signature-256': await signWebhook(env.FEEDBACK_GITHUB_WEBHOOK_SECRET, benignBody),
        },
        body: benignBody,
      }),
      env,
      ctx
    );
    assert.equal(benignResp.status, 200);
    assert.equal((await benignResp.json()).ignored, true);
    assert.equal(db.tables.assets.size, 2);

    // Label "spam" deletes assets WITHOUT blocking hash
    const spamBody = JSON.stringify({
      action: 'labeled',
      label: { name: 'spam' },
      issue: { number: issue703Num },
      repository: { full_name: 'yuan278501381/Tools3000' },
    });
    const spamResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/feedback/webhook/github', {
        method: 'POST',
        headers: {
          'content-type': 'application/json',
          'x-github-event': 'issues',
          'x-hub-signature-256': await signWebhook(env.FEEDBACK_GITHUB_WEBHOOK_SECRET, spamBody),
        },
        body: spamBody,
      }),
      env,
      ctx
    );
    assert.equal(spamResp.status, 200);
    const spamJson = await spamResp.json();
    assert.equal(spamJson.deletedAssets, 2);
    assert.equal(spamJson.blockedHashes, 0);
    assert.equal(db.tables.assets.size, 0);
    assert.equal(db.tables.blockedHashes.has(anotherCleanSha), false);

    // Submit issue #704 then label "malicious" -> deletes assets AND automatically blocks SHA-256!
    const abusePng = makeValidPng({ width: 14, height: 14 });
    const abuseCleanSha = await sha256HexBytes(validateAndSanitizeFeedbackMedia('image/png', abusePng).bytes);
    const r704 = await submitSample(abusePng, '704');
    assert.equal(r704.status, 201);
    const issue704Num = (await r704.json()).issueNumber;

    const malBody = JSON.stringify({
      action: 'labeled',
      label: { name: 'malicious' },
      issue: { number: issue704Num },
      repository: { full_name: 'yuan278501381/Tools3000' },
    });
    const malResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/feedback/webhook/github', {
        method: 'POST',
        headers: {
          'content-type': 'application/json',
          'x-github-event': 'issues',
          'x-hub-signature-256': await signWebhook(env.FEEDBACK_GITHUB_WEBHOOK_SECRET, malBody),
        },
        body: malBody,
      }),
      env,
      ctx
    );
    assert.equal(malResp.status, 200);
    const malJson = await malResp.json();
    assert.equal(malJson.deletedAssets, 2);
    assert.equal(malJson.blockedHashes, 2);
    assert.equal(db.tables.assets.size, 0);
    assert.equal(db.tables.blockedHashes.has(abuseCleanSha), true);

    // Submit issue #705 then issue deleted event -> deletes all assets cleanly
    const delPng = makeValidPng({ width: 18, height: 18 });
    const r705 = await submitSample(delPng, '705');
    assert.equal(r705.status, 201);
    const issue705Num = (await r705.json()).issueNumber;

    const delBody = JSON.stringify({
      action: 'deleted',
      issue: { number: issue705Num },
      repository: { full_name: 'yuan278501381/Tools3000' },
    });
    const delResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/feedback/webhook/github', {
        method: 'POST',
        headers: {
          'content-type': 'application/json',
          'x-github-event': 'issues',
          'x-hub-signature-256': await signWebhook(env.FEEDBACK_GITHUB_WEBHOOK_SECRET, delBody),
        },
        body: delBody,
      }),
      env,
      ctx
    );
    assert.equal(delResp.status, 200);
    const delJson = await delResp.json();
    assert.equal(delJson.deletedAssets, 2);
    assert.equal(delJson.blockedHashes, 0);
    assert.equal(db.tables.assets.size, 0);
  } finally {
    globalThis.fetch = origFetch;
  }
});
