#!/usr/bin/env node
/**
 * 构建 Tools3000 离线 OpenCC 压缩词典包 (resources/opencc/t3k_opencc.bin)
 * 数据源：BYVoid/OpenCC 官方词典（Apache-2.0 协议，固定提交哈希确保 100% 可复现）
 */

import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import zlib from 'node:zlib';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const REPO_ROOT = path.resolve(__dirname, '..');

const OPENCC_COMMIT = 'd2d21fda6606efb7b39bcc0225a8d2e567836651';
const RAW_BASE = `https://raw.githubusercontent.com/BYVoid/OpenCC/${OPENCC_COMMIT}`;
const OUTPUT_BIN = path.join(REPO_ROOT, 'resources', 'opencc', 't3k_opencc.bin');
const LICENSE_OUT = path.join(REPO_ROOT, 'third_party', 'licenses', 'opencc-Apache-2.0.txt');

const TABLE_IDS = {
  CjkCompat: 0,
  STPhrases: 1,
  STCharacters: 2,
  TSPhrases: 3,
  TSCharacters: 4,
  TWVariants: 5,
  TWVariantsPhrases: 6,
  TWVariantsRev: 7,
  TWVariantsRevPhrases: 8,
  TWPhrases: 9,
  TWPhrasesRev: 10,
  HKVariants: 11,
  HKVariantsPhrases: 12,
  HKVariantsRev: 13,
  HKVariantsRevPhrases: 14,
};

async function fetchText(relPath) {
  const url = `${RAW_BASE}/${relPath}`;
  const res = await fetch(url);
  if (!res.ok) {
    throw new Error(`HTTP ${res.status} fetching ${url}`);
  }
  return await res.text();
}

function parseOpenCcDict(text) {
  const entries = [];
  const reversePrefs = new Map();
  for (const rawLine of text.split(/\r?\n/)) {
    if (rawLine.startsWith('# @reverse-prefer:')) {
      const fields = rawLine.slice('# @reverse-prefer:'.length).trim().split(/\s+/);
      if (fields.length === 1 || fields.length === 2) {
        reversePrefs.set(fields[0], fields[fields.length - 1]);
      }
      continue;
    }
    if (!rawLine || rawLine.startsWith('#')) {
      continue;
    }
    const tabIdx = rawLine.indexOf('\t');
    if (tabIdx <= 0) {
      continue;
    }
    const key = rawLine.slice(0, tabIdx);
    const values = rawLine
      .slice(tabIdx + 1)
      .split(' ')
      .filter((v) => v.length > 0);
    if (values.length === 0) {
      continue;
    }
    entries.push({ key, values });
  }
  return { entries, reversePrefs };
}

function reverseOpenCcDict(parsed) {
  const map = new Map();
  for (const entry of parsed.entries) {
    for (const v of entry.values) {
      if (!map.has(v)) {
        map.set(v, []);
      }
      const list = map.get(v);
      if (!list.includes(entry.key)) {
        list.push(entry.key);
      }
    }
  }
  for (const [key, preferred] of parsed.reversePrefs.entries()) {
    const list = map.get(key);
    if (!list) {
      continue;
    }
    const idx = list.indexOf(preferred);
    if (idx > 0) {
      list.splice(idx, 1);
      list.unshift(preferred);
    }
  }
  const out = [];
  for (const [key, values] of map.entries()) {
    out.push([key, values[0]]);
  }
  return out;
}

function toPrimaryPairs(parsed) {
  const seen = new Map();
  for (const entry of parsed.entries) {
    if (!seen.has(entry.key)) {
      seen.set(entry.key, entry.values[0]);
    }
  }
  return Array.from(seen.entries());
}

function buildMaxMatchFn(tables) {
  const merged = new Map();
  let maxLen = 0;
  for (const pairs of tables) {
    for (const [k, v] of pairs) {
      if (!merged.has(k)) {
        merged.set(k, v);
        const cpLen = Array.from(k).length;
        if (cpLen > maxLen) {
          maxLen = cpLen;
        }
      }
    }
  }
  return (text) => {
    const cps = Array.from(text);
    const out = [];
    let i = 0;
    while (i < cps.length) {
      const limit = Math.min(maxLen, cps.length - i);
      let matched = false;
      for (let len = limit; len >= 1; len--) {
        const sub = cps.slice(i, i + len).join('');
        const repl = merged.get(sub);
        if (repl !== undefined) {
          out.push(repl);
          i += len;
          matched = true;
          break;
        }
      }
      if (!matched) {
        out.push(cps[i]);
        i += 1;
      }
    }
    return out.join('');
  };
}

function packTables(tables) {
  const chunks = [];
  const header = Buffer.alloc(2);
  header.writeUInt16LE(tables.length, 0);
  chunks.push(header);

  for (const { id, pairs } of tables) {
    const sorted = [...pairs].sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0));
    const tableHeader = Buffer.alloc(5);
    tableHeader.writeUInt8(id, 0);
    tableHeader.writeUInt32LE(sorted.length, 1);
    chunks.push(tableHeader);

    for (const [k, v] of sorted) {
      const kb = Buffer.from(k, 'utf8');
      const vb = Buffer.from(v, 'utf8');
      if (kb.length > 0xffff || vb.length > 0xffff) {
        throw new Error(`Entry too large: ${k}`);
      }
      const lenBuf = Buffer.alloc(4);
      lenBuf.writeUInt16LE(kb.length, 0);
      lenBuf.writeUInt16LE(vb.length, 2);
      chunks.push(lenBuf, kb, vb);
    }
  }

  const rawPayload = Buffer.concat(chunks);
  const compressed = zlib.deflateSync(rawPayload, { level: 9 });
  const fileHeader = Buffer.alloc(12);
  fileHeader.write('T3OC', 0, 'ascii');
  fileHeader.writeUInt32LE(1, 4);
  fileHeader.writeUInt32LE(rawPayload.length, 8);
  return {
    binary: Buffer.concat([fileHeader, compressed]),
    rawSize: rawPayload.length,
    compressedSize: compressed.length,
  };
}

async function main() {
  console.log(`[INFO] Fetching OpenCC official dictionaries @ ${OPENCC_COMMIT}...`);
  const sourceFiles = [
    'CJK_Compatibility_Ideographs.txt',
    'STPhrases.txt',
    'STCharacters.txt',
    'TSPhrases.txt',
    'TSCharacters.txt',
    'TWVariants.txt',
    'TWVariantsPhrases.txt',
    'TWVariantsRevPhrases.txt',
    'TWPhrases.txt',
    'TWPhrasesRev.txt',
    'HKVariants.txt',
    'HKVariantsPhrases.txt',
    'HKVariantsRevPhrases.txt',
  ];

  const [licenseText, ...dictTexts] = await Promise.all([
    fetchText('LICENSE'),
    ...sourceFiles.map((name) => fetchText(`data/dictionary/${name}`)),
  ]);

  const parsed = {};
  sourceFiles.forEach((name, idx) => {
    parsed[name] = parseOpenCcDict(dictTexts[idx]);
  });

  const cjkCompat = toPrimaryPairs(parsed['CJK_Compatibility_Ideographs.txt']);
  const stPhrasesBase = toPrimaryPairs(parsed['STPhrases.txt']);
  const stChars = toPrimaryPairs(parsed['STCharacters.txt']);
  const tsPhrases = toPrimaryPairs(parsed['TSPhrases.txt']);
  const tsChars = toPrimaryPairs(parsed['TSCharacters.txt']);
  const twVariants = toPrimaryPairs(parsed['TWVariants.txt']);
  const twVariantsPhrases = toPrimaryPairs(parsed['TWVariantsPhrases.txt']);
  const twVariantsRev = reverseOpenCcDict(parsed['TWVariants.txt']);
  const twVariantsRevPhrases = toPrimaryPairs(parsed['TWVariantsRevPhrases.txt']);
  const twPhrases = toPrimaryPairs(parsed['TWPhrases.txt']);
  const twPhrasesRev = toPrimaryPairs(parsed['TWPhrasesRev.txt']);
  const hkVariants = toPrimaryPairs(parsed['HKVariants.txt']);
  const hkVariantsPhrases = toPrimaryPairs(parsed['HKVariantsPhrases.txt']);
  const hkVariantsRev = reverseOpenCcDict(parsed['HKVariants.txt']);
  const hkVariantsRevPhrases = toPrimaryPairs(parsed['HKVariantsRevPhrases.txt']);

  // 对齐 OpenCC STPhrases_GeneratedFromRegionalPhrases 语义：
  // 若 TWPhrases / TWVariantsPhrases / HKVariantsPhrases 中的多字词经 t2s 转回简体后，
  // 再经 s2t 无法还原为该繁体键，则补充进 STPhrases 保证区域词库可正确命中。
  const t2sFn = buildMaxMatchFn([tsPhrases, tsChars]);
  const s2tFn = buildMaxMatchFn([stPhrasesBase, stChars]);
  const stPhraseMap = new Map(stPhrasesBase);
  let generatedRegionalCount = 0;
  for (const regional of [twPhrases, twVariantsPhrases, hkVariantsPhrases]) {
    for (const [tradKey] of regional) {
      if (Array.from(tradKey).length < 2) {
        continue;
      }
      const simpKey = t2sFn(tradKey);
      if (!stPhraseMap.has(simpKey) && s2tFn(simpKey) !== tradKey) {
        stPhraseMap.set(simpKey, tradKey);
        generatedRegionalCount += 1;
      }
    }
  }
  const stPhrases = Array.from(stPhraseMap.entries());

  const tables = [
    { id: TABLE_IDS.CjkCompat, name: 'CJK_Compatibility_Ideographs', pairs: cjkCompat },
    { id: TABLE_IDS.STPhrases, name: 'STPhrases', pairs: stPhrases },
    { id: TABLE_IDS.STCharacters, name: 'STCharacters', pairs: stChars },
    { id: TABLE_IDS.TSPhrases, name: 'TSPhrases', pairs: tsPhrases },
    { id: TABLE_IDS.TSCharacters, name: 'TSCharacters', pairs: tsChars },
    { id: TABLE_IDS.TWVariants, name: 'TWVariants', pairs: twVariants },
    { id: TABLE_IDS.TWVariantsPhrases, name: 'TWVariantsPhrases', pairs: twVariantsPhrases },
    { id: TABLE_IDS.TWVariantsRev, name: 'TWVariantsRev', pairs: twVariantsRev },
    { id: TABLE_IDS.TWVariantsRevPhrases, name: 'TWVariantsRevPhrases', pairs: twVariantsRevPhrases },
    { id: TABLE_IDS.TWPhrases, name: 'TWPhrases', pairs: twPhrases },
    { id: TABLE_IDS.TWPhrasesRev, name: 'TWPhrasesRev', pairs: twPhrasesRev },
    { id: TABLE_IDS.HKVariants, name: 'HKVariants', pairs: hkVariants },
    { id: TABLE_IDS.HKVariantsPhrases, name: 'HKVariantsPhrases', pairs: hkVariantsPhrases },
    { id: TABLE_IDS.HKVariantsRev, name: 'HKVariantsRev', pairs: hkVariantsRev },
    { id: TABLE_IDS.HKVariantsRevPhrases, name: 'HKVariantsRevPhrases', pairs: hkVariantsRevPhrases },
  ];

  const { binary, rawSize, compressedSize } = packTables(tables);
  fs.mkdirSync(path.dirname(OUTPUT_BIN), { recursive: true });
  fs.writeFileSync(OUTPUT_BIN, binary);

  fs.mkdirSync(path.dirname(LICENSE_OUT), { recursive: true });
  fs.writeFileSync(LICENSE_OUT, licenseText, 'utf8');

  const sha256 = crypto.createHash('sha256').update(binary).digest('hex');
  console.log(`[OK] Generated ${path.relative(REPO_ROOT, OUTPUT_BIN)}`);
  console.log(`     Raw payload: ${(rawSize / 1024).toFixed(1)} KB -> Compressed: ${(binary.length / 1024).toFixed(1)} KB (deflate=${(compressedSize / 1024).toFixed(1)} KB)`);
  console.log(`     Regional STPhrases supplement: +${generatedRegionalCount} entries`);
  console.log(`     SHA-256: ${sha256}`);
  for (const t of tables) {
    console.log(`     [${String(t.id).padStart(2, '0')}] ${t.name}: ${t.pairs.length} entries`);
  }
}

main().catch((err) => {
  console.error(`[ERROR] ${err.message}`);
  process.exit(1);
});
