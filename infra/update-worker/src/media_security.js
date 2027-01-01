// ─────────────────────────────────────────────────────────────────────────────
// Tools3000 Feedback Media Security & Zero-Dependency Lossless Sanitizer
//
// Copyright (c) 2026 Yy1 (yuan278501381). GPL-3.0 License.
//
// Defense-in-depth container validation & metadata stripping for:
// - PNG  : strict chunk walk, IHDR->IDAT->IEND, zero trailing bytes, lossless metadata strip
// - JPEG : strict marker/entropy walk, SOF dims, zero trailing EOI, EXIF/COM/APP3..15 strip
// - WebP : strict RIFF size == bytes.length, VP8/VP8L/VP8X dims, EXIF/XMP strip + flag clear
// - GIF  : strict LSD/image/extension sub-block walk, zero trailing 0x3B, comment strip
// - MP4  : strict ISO BMFF top-level box chain, ftyp+moov+mdat, meta/udta strip, zero trailing, archive scan
// - WebM : strict EBML header DocType=="webm", full Segment walk (Info/Tracks/Cluster required), Attachments/Tags Void strip, full archive/PE/ELF scan
// ─────────────────────────────────────────────────────────────────────────────

export const MAX_IMAGE_DIM = 8192;
export const MAX_IMAGE_PIXELS = 33_554_432;
export const MAX_ANIM_DIM = 4096;
export const MAX_ANIM_PIXELS = 16_777_216;
export const MAX_ANIM_FRAMES = 600;
export const MAX_JPEG_ICC_BYTES = 65_536;
export const MAX_MP4_METADATA_BYTES = 256 * 1024;
export const WEBM_TAIL_SCAN_BYTES = 65_536;

const MAX_PNG_ICCP_BYTES = 256 * 1024;
const MAX_WEBP_ICCP_BYTES = 65_536;
const MAX_CONTAINER_CHUNKS = 16_384;

const PNG_SIGNATURE = new Uint8Array([0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]);
const PNG_SAFE_CHUNKS = new Set([
  'IHDR', 'PLTE', 'tRNS', 'IDAT', 'IEND',
  'gAMA', 'cHRM', 'sRGB', 'iCCP', 'sBIT', 'pHYs', 'bKGD',
  'acTL', 'fcTL', 'fdAT',
]);

const JPEG_SOF_MARKERS = new Set([
  0xC0, 0xC1, 0xC2, 0xC3,
  0xC5, 0xC6, 0xC7,
  0xC9, 0xCA, 0xCB,
  0xCD, 0xCE, 0xCF,
]);
const JPEG_ICC_PREFIX = [
  0x49, 0x43, 0x43, 0x5F, 0x50, 0x52, 0x4F, 0x46, 0x49, 0x4C, 0x45, 0x00, // "ICC_PROFILE\0"
];

const WEBP_SAFE_CHUNKS = new Set([
  'VP8 ', 'VP8L', 'VP8X', 'ALPH', 'ANIM', 'ANMF', 'ICCP',
]);

const MP4_SAFE_TOP_BOXES = new Set([
  'ftyp', 'moov', 'mdat', 'free', 'skip', 'wide', 'styp', 'sidx', 'moof',
]);
const MP4_STRIP_TOP_BOXES = new Set(['meta', 'udta']);

const WEBM_SEGMENT_CHILD_IDS = new Set([
  0x114D9B74, // SeekHead
  0x1549A966, // Info
  0x1654AE6B, // Tracks
  0x1F43B675, // Cluster
  0x1C53BB6B, // Cues
  0x1043A770, // Chapters
  0xEC,       // Void
  0xBF,       // CRC-32
]);

const WEBM_STRIP_CHILD_NAMES = new Map([
  [0x1941A469, 'Attachments'],
  [0x1254C367, 'Tags'],
]);

const WEBM_CLUSTER_CHILD_IDS = new Set([
  0xE7,   // Timecode
  0xA7,   // Position
  0xAB,   // PrevSize
  0xA3,   // SimpleBlock
  0xA0,   // BlockGroup
  0x5854, // SilentTracks
  0xEC,   // Void
  0xBF,   // CRC-32
]);

function fail(error) {
  return {
    ok: false,
    bytes: null,
    width: 0,
    height: 0,
    isAnimated: false,
    strippedChunks: [],
    error,
  };
}

function succeed(bytes, width, height, isAnimated, strippedChunks = []) {
  return {
    ok: true,
    bytes,
    width,
    height,
    isAnimated: Boolean(isAnimated),
    strippedChunks,
    error: '',
  };
}

function readU16BE(bytes, off) {
  return (bytes[off] << 8) | bytes[off + 1];
}

function readU32BE(bytes, off) {
  return (
    (bytes[off] << 24) |
    (bytes[off + 1] << 16) |
    (bytes[off + 2] << 8) |
    bytes[off + 3]
  ) >>> 0;
}

function readU16LE(bytes, off) {
  return bytes[off] | (bytes[off + 1] << 8);
}

function readU24LE(bytes, off) {
  return bytes[off] | (bytes[off + 1] << 8) | (bytes[off + 2] << 16);
}

function readU32LE(bytes, off) {
  return (
    bytes[off] |
    (bytes[off + 1] << 8) |
    (bytes[off + 2] << 16) |
    (bytes[off + 3] << 24)
  ) >>> 0;
}

function writeU32LE(bytes, off, value) {
  bytes[off] = value & 0xFF;
  bytes[off + 1] = (value >>> 8) & 0xFF;
  bytes[off + 2] = (value >>> 16) & 0xFF;
  bytes[off + 3] = (value >>> 24) & 0xFF;
}

function concatUint8Arrays(parts) {
  let total = 0;
  for (let i = 0; i < parts.length; i++) {
    total += parts[i].byteLength;
  }
  const out = new Uint8Array(total);
  let pos = 0;
  for (let i = 0; i < parts.length; i++) {
    out.set(parts[i], pos);
    pos += parts[i].byteLength;
  }
  return out;
}

function isAsciiLetter(b) {
  return (b >= 0x41 && b <= 0x5A) || (b >= 0x61 && b <= 0x7A);
}

function isPrintableAscii(b) {
  return b >= 0x20 && b <= 0x7E;
}

function readAsciiFourCC(bytes, off) {
  return String.fromCharCode(bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]);
}

function validateDimensions(width, height, isAnimated) {
  if (!Number.isFinite(width) || !Number.isFinite(height) || width <= 0 || height <= 0) {
    return { ok: false, error: 'invalid_media_dimensions' };
  }
  const maxDim = isAnimated ? MAX_ANIM_DIM : MAX_IMAGE_DIM;
  const maxPixels = isAnimated ? MAX_ANIM_PIXELS : MAX_IMAGE_PIXELS;
  if (width > maxDim || height > maxDim || width * height > maxPixels) {
    return { ok: false, error: 'media_pixel_bomb' };
  }
  return { ok: true, error: '' };
}

/**
 * 扫描指定字节区间是否夹带压缩包魔数（Rar! / PK\x03\x04 / 7z\xBC\xAF）。
 */
export function containsArchiveMagic(bytes, start = 0, end = bytes.length) {
  const from = Math.max(0, start);
  const limit = Math.min(bytes.length, end) - 4;
  for (let i = from; i <= limit; i++) {
    const b0 = bytes[i];
    if (b0 === 0x52 && bytes[i + 1] === 0x61 && bytes[i + 2] === 0x72 && bytes[i + 3] === 0x21) {
      return true; // "Rar!"
    }
    if (b0 === 0x50 && bytes[i + 1] === 0x4B && bytes[i + 2] === 0x03 && bytes[i + 3] === 0x04) {
      return true; // "PK\x03\x04" (ZIP)
    }
    if (b0 === 0x37 && bytes[i + 1] === 0x7A && bytes[i + 2] === 0xBC && bytes[i + 3] === 0xAF) {
      return true; // "7z\xBC\xAF"
    }
  }
  return false;
}

/**
 * 扫描指定字节区间是否夹带真实可执行文件头特征（仅多字段严格校验 PE 与 ELF，
 * 绝不匹配 4 字节 Mach-O 魔数以防止压缩视频熵流误报）。
 */
export function containsExecutableMagic(bytes, start = 0, end = bytes.length) {
  const from = Math.max(0, start);
  const limitEnd = Math.min(bytes.length, end);

  for (let i = from; i <= limitEnd - 4; i++) {
    const b0 = bytes[i];

    // PE: "MZ" + 界内合法 e_lfanew -> "PE\0\0"
    if (b0 === 0x4D && bytes[i + 1] === 0x5A && i + 0x40 <= limitEnd) {
      const eLfanew = readU32LE(bytes, i + 0x3C);
      if (eLfanew >= 0x40 && eLfanew <= 0x100000 && i + eLfanew + 4 <= limitEnd) {
        const peOff = i + eLfanew;
        if (
          bytes[peOff] === 0x50 &&
          bytes[peOff + 1] === 0x45 &&
          bytes[peOff + 2] === 0x00 &&
          bytes[peOff + 3] === 0x00
        ) {
          return true;
        }
      }
    }

    // ELF: "\x7FELF" + 合法 EI_CLASS (1|2) / EI_DATA (1|2) / EI_VERSION (1)
    if (
      b0 === 0x7F &&
      bytes[i + 1] === 0x45 &&
      bytes[i + 2] === 0x4C &&
      bytes[i + 3] === 0x46 &&
      i + 16 <= limitEnd
    ) {
      const eiClass = bytes[i + 4];
      const eiData = bytes[i + 5];
      const eiVersion = bytes[i + 6];
      if (
        (eiClass === 1 || eiClass === 2) &&
        (eiData === 1 || eiData === 2) &&
        eiVersion === 1
      ) {
        return true;
      }
    }
  }
  return false;
}

function containsEbmlHeaderSignature(bytes, start, end) {
  const from = Math.max(0, start);
  const limit = Math.min(bytes.length, end) - 4;
  for (let i = from; i <= limit; i++) {
    if (
      bytes[i] === 0x1A &&
      bytes[i + 1] === 0x45 &&
      bytes[i + 2] === 0xDF &&
      bytes[i + 3] === 0xA3
    ) {
      return true;
    }
  }
  return false;
}

// ── PNG 严格 Chunk 解析与无损元数据剥离 ───────────────────────────────────────

function sanitizePng(bytes) {
  if (bytes.length < 8) {
    return fail('invalid_screenshot_magic');
  }
  for (let i = 0; i < 8; i++) {
    if (bytes[i] !== PNG_SIGNATURE[i]) {
      return fail('invalid_screenshot_magic');
    }
  }

  const keptParts = [PNG_SIGNATURE];
  const strippedChunks = [];
  let offset = 8;
  let chunkIndex = 0;
  let width = 0;
  let height = 0;
  let isAnimated = false;
  let fctlCount = 0;
  let hasIdat = false;
  let sawIend = false;
  let totalIccpBytes = 0;

  while (offset < bytes.length) {
    if (chunkIndex >= MAX_CONTAINER_CHUNKS) {
      return fail('invalid_media_structure');
    }
    if (offset + 12 > bytes.length) {
      return fail('invalid_media_structure');
    }

    const chunkLen = readU32BE(bytes, offset);
    if (chunkLen > 0x7FFFFFFF) {
      return fail('invalid_media_structure');
    }
    const dataOff = offset + 8;
    const chunkEnd = offset + 12 + chunkLen;
    if (chunkEnd > bytes.length) {
      return fail('invalid_media_structure');
    }

    const t0 = bytes[offset + 4];
    const t1 = bytes[offset + 5];
    const t2 = bytes[offset + 6];
    const t3 = bytes[offset + 7];
    if (!isAsciiLetter(t0) || !isAsciiLetter(t1) || !isAsciiLetter(t2) || !isAsciiLetter(t3)) {
      return fail('invalid_media_structure');
    }
    const type = String.fromCharCode(t0, t1, t2, t3);

    if (chunkIndex === 0) {
      if (type !== 'IHDR' || chunkLen !== 13) {
        return fail('invalid_media_structure');
      }
      width = readU32BE(bytes, dataOff);
      height = readU32BE(bytes, dataOff + 4);
      const dimPreCheck = validateDimensions(width, height, false);
      if (!dimPreCheck.ok) {
        return fail(dimPreCheck.error);
      }
    } else if (type === 'IHDR') {
      return fail('invalid_media_structure');
    }

    if (type === 'IDAT') {
      hasIdat = true;
    } else if (type === 'acTL') {
      if (chunkLen !== 8) {
        return fail('invalid_media_structure');
      }
      const numFrames = readU32BE(bytes, dataOff);
      if (numFrames === 0) {
        return fail('invalid_media_structure');
      }
      if (numFrames > MAX_ANIM_FRAMES) {
        return fail('media_too_many_frames');
      }
      isAnimated = true;
    } else if (type === 'fcTL') {
      if (chunkLen !== 26) {
        return fail('invalid_media_structure');
      }
      fctlCount += 1;
      if (fctlCount > MAX_ANIM_FRAMES) {
        return fail('media_too_many_frames');
      }
    }

    if (type === 'IEND') {
      if (chunkLen !== 0) {
        return fail('invalid_media_structure');
      }
      if (chunkEnd !== bytes.length) {
        return fail('invalid_media_trailing_bytes');
      }
      if (strippedChunks.length > 0) {
        keptParts.push(bytes.subarray(offset, chunkEnd));
      }
      sawIend = true;
      offset = chunkEnd;
      break;
    }

    if (PNG_SAFE_CHUNKS.has(type)) {
      if (type === 'iCCP') {
        totalIccpBytes += chunkLen;
        if (totalIccpBytes > MAX_PNG_ICCP_BYTES || containsArchiveMagic(bytes, dataOff, dataOff + chunkLen)) {
          strippedChunks.push(type);
        } else {
          keptParts.push(bytes.subarray(offset, chunkEnd));
        }
      } else {
        keptParts.push(bytes.subarray(offset, chunkEnd));
      }
    } else {
      strippedChunks.push(type);
    }

    offset = chunkEnd;
    chunkIndex += 1;
  }

  if (!sawIend || !hasIdat) {
    return fail('invalid_media_structure');
  }

  const finalDimCheck = validateDimensions(width, height, isAnimated);
  if (!finalDimCheck.ok) {
    return fail(finalDimCheck.error);
  }

  const out = strippedChunks.length === 0 ? bytes : concatUint8Arrays(keptParts);
  return succeed(out, width, height, isAnimated, strippedChunks);
}

// ── JPEG 严格 Marker/熵流遍历与 EXIF/COM/APP3..15 剥离 ─────────────────────────

function isJpegIccProfilePayload(bytes, dataOff, payloadLen) {
  if (payloadLen < JPEG_ICC_PREFIX.length) return false;
  for (let i = 0; i < JPEG_ICC_PREFIX.length; i++) {
    if (bytes[dataOff + i] !== JPEG_ICC_PREFIX[i]) return false;
  }
  return true;
}

function sanitizeJpeg(bytes) {
  if (bytes.length < 4 || bytes[0] !== 0xFF || bytes[1] !== 0xD8 || bytes[2] !== 0xFF) {
    return fail('invalid_screenshot_magic');
  }

  const keptParts = [bytes.subarray(0, 2)];
  const strippedChunks = [];
  let offset = 2;
  let width = 0;
  let height = 0;
  let sawSof = false;
  let sawSos = false;
  let sawEoi = false;
  let totalIccBytes = 0;
  let markerCount = 0;
  let collapsedFfPadding = false;

  while (offset < bytes.length) {
    if (markerCount >= MAX_CONTAINER_CHUNKS) {
      return fail('invalid_media_structure');
    }
    if (bytes[offset] !== 0xFF) {
      return fail('invalid_media_structure');
    }
    const ffRunStart = offset;
    while (offset < bytes.length && bytes[offset] === 0xFF) {
      offset += 1;
    }
    if (offset >= bytes.length) {
      return fail('invalid_media_structure');
    }
    if (offset - ffRunStart > 1) {
      collapsedFfPadding = true;
    }

    const marker = bytes[offset++];
    const markerStart = offset - 2;
    markerCount += 1;

    if (marker === 0x00 || marker === 0xD8) {
      return fail('invalid_media_structure');
    }

    if (marker === 0xD9) {
      if (offset !== bytes.length) {
        return fail('invalid_media_trailing_bytes');
      }
      keptParts.push(
        offset - ffRunStart === 2 ? bytes.subarray(markerStart, offset) : new Uint8Array([0xFF, 0xD9])
      );
      sawEoi = true;
      break;
    }

    // Standalone markers without 2-byte length
    if (marker === 0x01 || (marker >= 0xD0 && marker <= 0xD7)) {
      continue;
    }

    if (offset + 2 > bytes.length) {
      return fail('invalid_media_structure');
    }
    const segLen = readU16BE(bytes, offset);
    if (segLen < 2 || offset + segLen > bytes.length) {
      return fail('invalid_media_structure');
    }
    const segEnd = offset + segLen;
    const payloadOff = offset + 2;
    const payloadLen = segLen - 2;
    const pushSeg = () => {
      if (offset - ffRunStart === 2) {
        keptParts.push(bytes.subarray(markerStart, segEnd));
      } else {
        keptParts.push(new Uint8Array([0xFF, marker]), bytes.subarray(offset, segEnd));
      }
    };

    if (JPEG_SOF_MARKERS.has(marker)) {
      if (segLen < 8) {
        return fail('invalid_media_structure');
      }
      const h = readU16BE(bytes, offset + 3);
      const w = readU16BE(bytes, offset + 5);
      const dimCheck = validateDimensions(w, h, false);
      if (!dimCheck.ok) {
        return fail(dimCheck.error);
      }
      width = w;
      height = h;
      sawSof = true;
      pushSeg();
      offset = segEnd;
      continue;
    }

    if (marker === 0xDA) {
      // SOS header + entropy-coded scan stream
      if (!sawSof) {
        return fail('invalid_media_structure');
      }
      sawSos = true;

      let scanPos = segEnd;
      let entropyEnd = -1;
      while (scanPos < bytes.length) {
        if (bytes[scanPos] !== 0xFF) {
          scanPos += 1;
          continue;
        }
        const ffStart = scanPos;
        let p = scanPos + 1;
        while (p < bytes.length && bytes[p] === 0xFF) {
          p += 1;
        }
        if (p >= bytes.length) {
          return fail('invalid_media_structure');
        }
        const nextByte = bytes[p];
        if (nextByte === 0x00) {
          if (p !== ffStart + 1) {
            return fail('invalid_media_structure');
          }
          scanPos = p + 1;
          continue;
        }
        if (nextByte >= 0xD0 && nextByte <= 0xD7) {
          scanPos = p + 1;
          continue;
        }
        entropyEnd = ffStart;
        break;
      }

      if (entropyEnd < 0) {
        return fail('invalid_media_structure');
      }
      if (offset - ffRunStart === 2) {
        keptParts.push(bytes.subarray(markerStart, entropyEnd));
      } else {
        keptParts.push(new Uint8Array([0xFF, 0xDA]), bytes.subarray(offset, entropyEnd));
      }
      offset = entropyEnd;
      continue;
    }

    if (marker === 0xE1) {
      strippedChunks.push('APP1');
    } else if (marker >= 0xE3 && marker <= 0xEF) {
      strippedChunks.push(`APP${marker - 0xE0}`);
    } else if (marker === 0xFE) {
      strippedChunks.push('COM');
    } else if (marker === 0xE2) {
      if (
        isJpegIccProfilePayload(bytes, payloadOff, payloadLen) &&
        totalIccBytes + payloadLen <= MAX_JPEG_ICC_BYTES &&
        !containsArchiveMagic(bytes, payloadOff, segEnd)
      ) {
        totalIccBytes += payloadLen;
        pushSeg();
      } else {
        strippedChunks.push('APP2');
      }
    } else if (
      marker === 0xE0 ||
      marker === 0xDB ||
      marker === 0xC4 ||
      marker === 0xCC ||
      marker === 0xDD
    ) {
      if (marker === 0xE0 && containsArchiveMagic(bytes, payloadOff, segEnd)) {
        strippedChunks.push('APP0');
      } else {
        pushSeg();
      }
    } else {
      strippedChunks.push(`MARKER_0x${marker.toString(16).toUpperCase()}`);
    }

    offset = segEnd;
  }

  if (!sawSof || !sawSos || !sawEoi) {
    return fail('invalid_media_structure');
  }

  const out = (strippedChunks.length === 0 && !collapsedFfPadding)
    ? bytes
    : concatUint8Arrays(keptParts);
  return succeed(out, width, height, false, strippedChunks);
}

// ── WebP (RIFF) 严格边界、宽高校验与 EXIF/XMP 剥离 ───────────────────────────

function sanitizeWebp(bytes) {
  if (
    bytes.length < 12 ||
    bytes[0] !== 0x52 || bytes[1] !== 0x49 || bytes[2] !== 0x46 || bytes[3] !== 0x46 ||
    bytes[8] !== 0x57 || bytes[9] !== 0x45 || bytes[10] !== 0x42 || bytes[11] !== 0x50
  ) {
    return fail('invalid_screenshot_magic');
  }

  const riffSize = readU32LE(bytes, 4);
  if (riffSize < 4) {
    return fail('invalid_media_structure');
  }
  const declaredTotal = riffSize + 8;
  if (declaredTotal < bytes.length) {
    return fail('invalid_media_trailing_bytes');
  }
  if (declaredTotal > bytes.length) {
    return fail('invalid_media_structure');
  }

  const keptChunks = [];
  const strippedChunks = [];
  let vp8xChunkIndex = -1;
  let vp8xNeedsClear = false;
  let needsPaddingFix = false;
  let offset = 12;
  let width = 0;
  let height = 0;
  let isAnimated = false;
  let hasImageChunk = false;
  let chunkCount = 0;
  let strippedIcc = false;

  while (offset < bytes.length) {
    if (chunkCount >= MAX_CONTAINER_CHUNKS) {
      return fail('invalid_media_structure');
    }
    if (offset + 8 > bytes.length) {
      return fail('invalid_media_structure');
    }
    for (let i = 0; i < 4; i++) {
      if (!isPrintableAscii(bytes[offset + i])) {
        return fail('invalid_media_structure');
      }
    }
    const fourCC = readAsciiFourCC(bytes, offset);
    const chunkSize = readU32LE(bytes, offset + 4);
    const pad = chunkSize & 1;
    const dataOff = offset + 8;
    const dataEnd = dataOff + chunkSize;
    if (dataEnd > bytes.length) {
      return fail('invalid_media_structure');
    }
    const paddedEnd = dataEnd + pad;
    const nextOffset = paddedEnd <= bytes.length ? paddedEnd : dataEnd;
    if (paddedEnd > bytes.length && dataEnd !== bytes.length) {
      return fail('invalid_media_structure');
    }
    const pushRiffChunkView = () => {
      if (paddedEnd <= bytes.length) {
        keptChunks.push(bytes.subarray(offset, paddedEnd));
      } else {
        needsPaddingFix = true;
        keptChunks.push(buildEvenPaddedRiffChunk(bytes, offset, chunkSize));
      }
    };

    if (fourCC === 'VP8 ') {
      if (chunkSize < 10) {
        return fail('invalid_media_structure');
      }
      if (
        (bytes[dataOff] & 0x01) !== 0 ||
        bytes[dataOff + 3] !== 0x9D ||
        bytes[dataOff + 4] !== 0x01 ||
        bytes[dataOff + 5] !== 0x2A
      ) {
        return fail('invalid_media_structure');
      }
      const w = readU16LE(bytes, dataOff + 6) & 0x3FFF;
      const h = readU16LE(bytes, dataOff + 8) & 0x3FFF;
      if (width === 0 && height === 0) {
        width = w;
        height = h;
      }
      hasImageChunk = true;
    } else if (fourCC === 'VP8L') {
      if (chunkSize < 5 || bytes[dataOff] !== 0x2F) {
        return fail('invalid_media_structure');
      }
      const bits = readU32LE(bytes, dataOff + 1);
      const w = (bits & 0x3FFF) + 1;
      const h = ((bits >>> 14) & 0x3FFF) + 1;
      if (width === 0 && height === 0) {
        width = w;
        height = h;
      }
      hasImageChunk = true;
    } else if (fourCC === 'VP8X') {
      if (chunkSize !== 10 || chunkCount !== 0) {
        return fail('invalid_media_structure');
      }
      const flags = bytes[dataOff];
      if ((flags & 0x02) !== 0) {
        isAnimated = true;
      }
      if ((flags & (0x08 | 0x04)) !== 0) {
        vp8xNeedsClear = true;
      }
      width = readU24LE(bytes, dataOff + 4) + 1;
      height = readU24LE(bytes, dataOff + 7) + 1;
    } else if (fourCC === 'ANIM') {
      if (chunkSize < 6) {
        return fail('invalid_media_structure');
      }
      isAnimated = true;
    } else if (fourCC === 'ANMF') {
      if (chunkSize < 16) {
        return fail('invalid_media_structure');
      }
      const fw = readU24LE(bytes, dataOff + 6) + 1;
      const fh = readU24LE(bytes, dataOff + 9) + 1;
      const frameCheck = validateDimensions(fw, fh, true);
      if (!frameCheck.ok) {
        return fail(frameCheck.error);
      }
      isAnimated = true;
      hasImageChunk = true;
    }

    if (fourCC === 'EXIF' || fourCC === 'XMP ') {
      strippedChunks.push(fourCC.trim());
    } else if (fourCC === 'ICCP') {
      if (chunkSize > MAX_WEBP_ICCP_BYTES || containsArchiveMagic(bytes, dataOff, dataEnd)) {
        strippedChunks.push('ICCP');
        strippedIcc = true;
      } else {
        pushRiffChunkView();
      }
    } else if (WEBP_SAFE_CHUNKS.has(fourCC)) {
      if (fourCC === 'VP8X') {
        vp8xChunkIndex = keptChunks.length;
        keptChunks.push(buildEvenPaddedRiffChunk(bytes, offset, chunkSize));
      } else {
        pushRiffChunkView();
      }
    } else {
      strippedChunks.push(fourCC.trim() || 'UNKNOWN');
    }

    offset = nextOffset;
    chunkCount += 1;
  }

  if (!hasImageChunk) {
    return fail('invalid_media_structure');
  }

  const dimCheck = validateDimensions(width, height, isAnimated);
  if (!dimCheck.ok) {
    return fail(dimCheck.error);
  }

  if (strippedChunks.length === 0 && !vp8xNeedsClear && !needsPaddingFix) {
    return succeed(bytes, width, height, isAnimated, strippedChunks);
  }

  if (vp8xChunkIndex >= 0) {
    // 清除 EXIF (bit 3 = 0x08) 与 XMP (bit 2 = 0x04) 标志位；若剥离了 ICCP 同步清除 bit 5 (0x20)
    const vp8xChunkRef = keptChunks[vp8xChunkIndex];
    let flags = vp8xChunkRef[8];
    flags &= ~(0x08 | 0x04);
    if (strippedIcc) {
      flags &= ~0x20;
    }
    vp8xChunkRef[8] = flags;
  }

  let bodyBytes = 4; // "WEBP"
  for (let i = 0; i < keptChunks.length; i++) {
    bodyBytes += keptChunks[i].byteLength;
  }
  const header = new Uint8Array(12);
  header.set([0x52, 0x49, 0x46, 0x46], 0);
  writeU32LE(header, 4, bodyBytes);
  header.set([0x57, 0x45, 0x42, 0x50], 8);

  return succeed(concatUint8Arrays([header, ...keptChunks]), width, height, isAnimated, strippedChunks);
}

function buildEvenPaddedRiffChunk(bytes, offset, chunkSize) {
  const pad = chunkSize & 1;
  const out = new Uint8Array(8 + chunkSize + pad);
  out.set(bytes.subarray(offset, offset + 8 + chunkSize), 0);
  return out;
}

// ── GIF (GIF87a / GIF89a) 严格块遍历、零尾随与注释剥离 ───────────────────────

function skipGifSubBlocks(bytes, startPos) {
  let pos = startPos;
  let subBlocks = 0;
  while (pos < bytes.length) {
    if (subBlocks >= MAX_CONTAINER_CHUNKS) {
      return -1;
    }
    const len = bytes[pos++];
    if (len === 0) {
      return pos;
    }
    if (pos + len > bytes.length) {
      return -1;
    }
    pos += len;
    subBlocks += 1;
  }
  return -1;
}

function isSafeGifAppExtension(bytes, extStart, extEnd) {
  // Standard Application Extension: [0x21][0xFF][0x0B][11-byte appId+auth]...
  if (extEnd - extStart < 14 || bytes[extStart + 2] !== 11) {
    return false;
  }
  let id = '';
  for (let i = 0; i < 11; i++) {
    id += String.fromCharCode(bytes[extStart + 3 + i]);
  }
  return id === 'NETSCAPE2.0' || id === 'ANIMEXTS1.0';
}

function sanitizeGif(bytes) {
  if (
    bytes.length < 13 ||
    bytes[0] !== 0x47 || bytes[1] !== 0x49 || bytes[2] !== 0x46 || bytes[3] !== 0x38 ||
    (bytes[4] !== 0x37 && bytes[4] !== 0x39) || bytes[5] !== 0x61
  ) {
    return fail('invalid_screenshot_magic');
  }

  const width = readU16LE(bytes, 6);
  const height = readU16LE(bytes, 8);
  const dimCheck = validateDimensions(width, height, true);
  if (!dimCheck.ok) {
    return fail(dimCheck.error);
  }

  const packed = bytes[10];
  const hasGct = (packed & 0x80) !== 0;
  const gctSize = hasGct ? 3 * (1 << ((packed & 0x07) + 1)) : 0;
  const headerEnd = 13 + gctSize;
  if (headerEnd > bytes.length) {
    return fail('invalid_media_structure');
  }

  const keptParts = [bytes.subarray(0, headerEnd)];
  const strippedChunks = [];
  let offset = headerEnd;
  let frameCount = 0;
  let hasImage = false;
  let sawTrailer = false;
  let blockCount = 0;

  while (offset < bytes.length) {
    if (blockCount >= MAX_CONTAINER_CHUNKS) {
      return fail('invalid_media_structure');
    }
    const introducer = bytes[offset];
    blockCount += 1;

    if (introducer === 0x3B) {
      offset += 1;
      if (offset !== bytes.length) {
        return fail('invalid_media_trailing_bytes');
      }
      if (strippedChunks.length > 0) {
        keptParts.push(bytes.subarray(offset - 1, offset));
      }
      sawTrailer = true;
      break;
    }

    if (introducer === 0x2C) {
      // Image Descriptor (10 bytes) + optional LCT + LZW min code size + data sub-blocks
      if (offset + 10 > bytes.length) {
        return fail('invalid_media_structure');
      }
      frameCount += 1;
      if (frameCount > MAX_ANIM_FRAMES) {
        return fail('media_too_many_frames');
      }
      const imgW = readU16LE(bytes, offset + 5);
      const imgH = readU16LE(bytes, offset + 7);
      const imgDimCheck = validateDimensions(imgW, imgH, true);
      if (!imgDimCheck.ok) {
        return fail(imgDimCheck.error);
      }
      const imgPacked = bytes[offset + 9];
      const hasLct = (imgPacked & 0x80) !== 0;
      const lctSize = hasLct ? 3 * (1 << ((imgPacked & 0x07) + 1)) : 0;
      const lzwOff = offset + 10 + lctSize;
      if (lzwOff + 1 > bytes.length) {
        return fail('invalid_media_structure');
      }
      const lzwMinCodeSize = bytes[lzwOff];
      if (lzwMinCodeSize < 2 || lzwMinCodeSize > 12) {
        return fail('invalid_media_structure');
      }
      const endPos = skipGifSubBlocks(bytes, lzwOff + 1);
      if (endPos < 0) {
        return fail('invalid_media_structure');
      }
      keptParts.push(bytes.subarray(offset, endPos));
      hasImage = true;
      offset = endPos;
      continue;
    }

    if (introducer === 0x21) {
      if (offset + 2 > bytes.length) {
        return fail('invalid_media_structure');
      }
      const label = bytes[offset + 1];
      const endPos = skipGifSubBlocks(bytes, offset + 2);
      if (endPos < 0) {
        return fail('invalid_media_structure');
      }
      if (label === 0xFE) {
        strippedChunks.push('GIF_COMMENT');
      } else if (label === 0xF9) {
        // Graphic Control Extension must be fixed 8 bytes: 21 F9 04 [4B] 00
        if (endPos - offset !== 8 || bytes[offset + 2] !== 4) {
          return fail('invalid_media_structure');
        }
        keptParts.push(bytes.subarray(offset, endPos));
      } else if (label === 0xFF) {
        if (isSafeGifAppExtension(bytes, offset, endPos)) {
          keptParts.push(bytes.subarray(offset, endPos));
        } else {
          strippedChunks.push('GIF_APP_EXT');
        }
      } else {
        strippedChunks.push(`GIF_EXT_0x${label.toString(16).toUpperCase()}`);
      }
      offset = endPos;
      continue;
    }

    return fail('invalid_media_structure');
  }

  if (!sawTrailer || !hasImage) {
    return fail('invalid_media_structure');
  }

  const out = strippedChunks.length === 0 ? bytes : concatUint8Arrays(keptParts);
  return succeed(out, width, height, true, strippedChunks);
}

// ── MP4 (ISO BMFF) 严格顶层 Box 链校验、meta/udta 剥离与零尾随拒收 ──────────

function sanitizeMp4(bytes) {
  if (
    bytes.length < 12 ||
    bytes[4] !== 0x66 || bytes[5] !== 0x74 || bytes[6] !== 0x79 || bytes[7] !== 0x70
  ) {
    return fail('invalid_screenshot_magic');
  }

  const keptParts = [];
  const strippedChunks = [];
  let offset = 0;
  let boxIndex = 0;
  let hasFtyp = false;
  let hasMoov = false;
  let hasMdat = false;
  let metadataBytes = 0;

  while (offset < bytes.length) {
    const completeContainer = hasFtyp && hasMoov && hasMdat;
    if (boxIndex >= MAX_CONTAINER_CHUNKS) {
      return fail('invalid_media_structure');
    }
    if (offset + 8 > bytes.length) {
      return fail(completeContainer ? 'invalid_media_trailing_bytes' : 'invalid_media_structure');
    }

    const size32 = readU32BE(bytes, offset);
    const t0 = bytes[offset + 4];
    const t1 = bytes[offset + 5];
    const t2 = bytes[offset + 6];
    const t3 = bytes[offset + 7];
    const validTypeAscii =
      isPrintableAscii(t0) && isPrintableAscii(t1) && isPrintableAscii(t2) && isPrintableAscii(t3);
    if (!validTypeAscii) {
      return fail(completeContainer ? 'invalid_media_trailing_bytes' : 'invalid_media_structure');
    }
    const boxType = String.fromCharCode(t0, t1, t2, t3);

    if (boxIndex === 0 && boxType !== 'ftyp') {
      return fail('invalid_media_structure');
    }

    const isStrippedMetaBox = MP4_STRIP_TOP_BOXES.has(boxType);
    if (!MP4_SAFE_TOP_BOXES.has(boxType) && !isStrippedMetaBox) {
      return fail(completeContainer ? 'invalid_media_trailing_bytes' : 'invalid_media_structure');
    }

    // 禁止 size == 0（无限延伸到 EOF 会吞没尾随未知载荷）
    if (size32 === 0) {
      return fail('invalid_media_structure');
    }

    let boxSize = 0;
    let headerSize = 8;
    if (size32 === 1) {
      if (offset + 16 > bytes.length) {
        return fail(completeContainer ? 'invalid_media_trailing_bytes' : 'invalid_media_structure');
      }
      const hi = readU32BE(bytes, offset + 8);
      const lo = readU32BE(bytes, offset + 12);
      boxSize = hi * 0x100000000 + lo;
      headerSize = 16;
      if (!Number.isSafeInteger(boxSize) || boxSize < 16) {
        return fail('invalid_media_structure');
      }
    } else {
      if (size32 < 8) {
        return fail(completeContainer ? 'invalid_media_trailing_bytes' : 'invalid_media_structure');
      }
      boxSize = size32;
    }

    const boxEnd = offset + boxSize;
    if (boxEnd > bytes.length) {
      return fail(completeContainer ? 'invalid_media_trailing_bytes' : 'invalid_media_structure');
    }

    if (boxType === 'ftyp') {
      hasFtyp = true;
    } else if (boxType === 'moov') {
      hasMoov = true;
    } else if (boxType === 'mdat') {
      hasMdat = true;
    } else if (boxType === 'free' || boxType === 'skip' || isStrippedMetaBox) {
      metadataBytes += boxSize;
      if (metadataBytes > MAX_MP4_METADATA_BYTES) {
        return fail('invalid_media_structure');
      }
    }

    if (boxType !== 'mdat' && containsArchiveMagic(bytes, offset + headerSize, boxEnd)) {
      return fail('invalid_media_embedded_archive');
    }

    if (isStrippedMetaBox) {
      strippedChunks.push(boxType);
    } else {
      keptParts.push(bytes.subarray(offset, boxEnd));
    }

    offset = boxEnd;
    boxIndex += 1;
  }

  if (!hasFtyp || !hasMoov || !hasMdat || offset !== bytes.length) {
    return fail('invalid_media_structure');
  }

  const out = strippedChunks.length === 0 ? bytes : concatUint8Arrays(keptParts);
  return succeed(out, 0, 0, true, strippedChunks);
}

// ── WebM (EBML) 严格头解析、DocType=="webm" 与边界守卫 ────────────────────────

function readEbmlVintLength(firstByte, maxBytes) {
  if (firstByte === 0) return -1;
  for (let len = 1; len <= maxBytes; len++) {
    if ((firstByte & (0x80 >>> (len - 1))) !== 0) {
      return len;
    }
  }
  return -1;
}

function readEbmlElementId(bytes, pos, end = bytes.length) {
  if (pos >= end) return null;
  const len = readEbmlVintLength(bytes[pos], 4);
  if (len < 1 || pos + len > end) return null;
  let id = 0;
  for (let i = 0; i < len; i++) {
    id = (id * 256) + bytes[pos + i];
  }
  return { id, nextPos: pos + len };
}

function readEbmlDataSize(bytes, pos, end = bytes.length) {
  if (pos >= end) return null;
  const first = bytes[pos];
  const len = readEbmlVintLength(first, 8);
  if (len < 1 || pos + len > end) return null;

  const firstMask = (0x80 >>> (len - 1)) - 1;
  const firstVal = first & firstMask;
  let allOnes = firstVal === firstMask;
  let value = firstVal;

  for (let i = 1; i < len; i++) {
    const b = bytes[pos + i];
    if (b !== 0xFF) {
      allOnes = false;
    }
    value = (value * 256) + b;
  }

  if (allOnes) {
    return { unknown: true, value: -1, nextPos: pos + len };
  }
  if (!Number.isSafeInteger(value) || value < 0) {
    return null;
  }
  return { unknown: false, value, nextPos: pos + len };
}

function writeEbmlVoidInPlace(outBytes, start, length) {
  if (length < 2) return false;
  let vintWidth = 1;
  let payloadLen = length - 2;
  while (vintWidth <= 6) {
    const maxVal = (2 ** (7 * vintWidth)) - 2;
    payloadLen = length - 1 - vintWidth;
    if (payloadLen >= 0 && payloadLen <= maxVal) {
      break;
    }
    vintWidth += 1;
  }
  if (vintWidth > 6 || payloadLen < 0) return false;

  outBytes[start] = 0xEC; // EBML Void
  let rem = payloadLen;
  for (let i = vintWidth - 1; i >= 0; i--) {
    outBytes[start + 1 + i] = rem % 256;
    rem = Math.floor(rem / 256);
  }
  outBytes[start + 1] |= 0x80 >>> (vintWidth - 1);
  outBytes.fill(0x00, start + 1 + vintWidth, start + length);
  return true;
}

function sanitizeWebm(bytes) {
  if (
    bytes.length < 16 ||
    bytes[0] !== 0x1A || bytes[1] !== 0x45 || bytes[2] !== 0xDF || bytes[3] !== 0xA3
  ) {
    return fail('invalid_screenshot_magic');
  }

  const ebmlSize = readEbmlDataSize(bytes, 4, bytes.length);
  if (!ebmlSize || ebmlSize.unknown || ebmlSize.value <= 0) {
    return fail('invalid_media_structure');
  }
  const ebmlEnd = ebmlSize.nextPos + ebmlSize.value;
  if (ebmlEnd > bytes.length) {
    return fail('invalid_media_structure');
  }

  // 解析 EBML Header 内子元素，强制校验 DocType (0x4282) 精确等于 "webm"
  let docType = '';
  let hdrPos = ebmlSize.nextPos;
  let hdrElemCount = 0;
  while (hdrPos < ebmlEnd) {
    if (hdrElemCount >= 128) {
      return fail('invalid_media_structure');
    }
    const idInfo = readEbmlElementId(bytes, hdrPos, ebmlEnd);
    if (!idInfo) return fail('invalid_media_structure');
    const szInfo = readEbmlDataSize(bytes, idInfo.nextPos, ebmlEnd);
    if (!szInfo || szInfo.unknown) return fail('invalid_media_structure');
    const elemEnd = szInfo.nextPos + szInfo.value;
    if (elemEnd > ebmlEnd) return fail('invalid_media_structure');

    if (idInfo.id === 0x4282) {
      let strEnd = elemEnd;
      while (strEnd > szInfo.nextPos && bytes[strEnd - 1] === 0x00) {
        strEnd -= 1;
      }
      let s = '';
      for (let i = szInfo.nextPos; i < strEnd; i++) {
        s += String.fromCharCode(bytes[i]);
      }
      docType = s;
    }

    hdrPos = elemEnd;
    hdrElemCount += 1;
  }

  if (docType !== 'webm') {
    return fail('invalid_media_structure');
  }

  // EBML Header 后必须紧跟 Segment (0x18538067)
  if (
    ebmlEnd + 5 > bytes.length ||
    bytes[ebmlEnd] !== 0x18 ||
    bytes[ebmlEnd + 1] !== 0x53 ||
    bytes[ebmlEnd + 2] !== 0x80 ||
    bytes[ebmlEnd + 3] !== 0x67
  ) {
    return fail('invalid_media_structure');
  }

  const segSize = readEbmlDataSize(bytes, ebmlEnd + 4, bytes.length);
  if (!segSize) {
    return fail('invalid_media_structure');
  }

  const segBodyStart = segSize.nextPos;
  let segLimit = bytes.length;
  if (!segSize.unknown) {
    const segEnd = segBodyStart + segSize.value;
    if (segEnd > bytes.length) {
      return fail('invalid_media_structure');
    }
    if (segEnd < bytes.length) {
      return fail('invalid_media_trailing_bytes');
    }
    if (segSize.value === 0) {
      return fail('invalid_media_structure');
    }
    segLimit = segEnd;
  } else if (segBodyStart >= bytes.length) {
    return fail('invalid_media_structure');
  }

  // 全量扫描 WebM 头与 Segment 全载荷（含未知长度流式 Cluster 至 bytes.length）：
  // 拦截压缩包魔数、严格多字段校验的 PE/ELF 可执行体以及嵌入的第二个 EBML Header
  if (
    containsArchiveMagic(bytes, 0, segBodyStart) ||
    containsExecutableMagic(bytes, 0, segBodyStart)
  ) {
    return fail('invalid_media_embedded_archive');
  }
  if (
    containsArchiveMagic(bytes, segBodyStart, segLimit) ||
    containsExecutableMagic(bytes, segBodyStart, segLimit) ||
    containsEbmlHeaderSignature(bytes, segBodyStart, segLimit)
  ) {
    return fail(segSize.unknown ? 'invalid_media_trailing_bytes' : 'invalid_media_embedded_archive');
  }

  // 统一遍历已知长度与未知长度 Segment 顶层子元素，延迟拷贝仅在存在 Attachments/Tags 时才分配缓冲原地 Void 剥离
  const voidPatches = [];
  const strippedChunks = [];
  let cur = segBodyStart;
  let topChildren = 0;
  let hasInfo = false;
  let hasTracks = false;
  let hasCluster = false;

  while (cur < segLimit) {
    if (topChildren >= MAX_CONTAINER_CHUNKS) {
      return fail('invalid_media_structure');
    }
    const idInfo = readEbmlElementId(bytes, cur, segLimit);
    const stripName = idInfo ? WEBM_STRIP_CHILD_NAMES.get(idInfo.id) : undefined;
    const isSafeAllowed = idInfo ? WEBM_SEGMENT_CHILD_IDS.has(idInfo.id) : false;
    if (!idInfo || (!isSafeAllowed && !stripName)) {
      return fail(segSize.unknown && hasCluster ? 'invalid_media_trailing_bytes' : 'invalid_media_structure');
    }

    const szInfo = readEbmlDataSize(bytes, idInfo.nextPos, segLimit);
    if (!szInfo) {
      return fail('invalid_media_structure');
    }
    if (szInfo.unknown) {
      // 仅允许未知长度 Segment 中的流式 Cluster (0x1F43B675) 声明 unknown-size
      if (!segSize.unknown || idInfo.id !== 0x1F43B675) {
        return fail('invalid_media_structure');
      }
      hasCluster = true;

      let clusterPos = szInfo.nextPos;
      let clusterChildren = 0;
      while (clusterPos < segLimit) {
        if (clusterChildren >= MAX_CONTAINER_CHUNKS) {
          return fail('invalid_media_structure');
        }
        const childIdInfo = readEbmlElementId(bytes, clusterPos, segLimit);
        if (!childIdInfo) {
          return fail('invalid_media_structure');
        }
        // 遇到 4 字节 Segment 级元素 ID (首字节 0x10..0x1F) 时结束当前未知长度 Cluster 并恢复 Segment 顶层遍历
        if (childIdInfo.nextPos - clusterPos === 4) {
          break;
        }
        if (!WEBM_CLUSTER_CHILD_IDS.has(childIdInfo.id)) {
          return fail('invalid_media_structure');
        }
        const childSzInfo = readEbmlDataSize(bytes, childIdInfo.nextPos, segLimit);
        if (!childSzInfo || childSzInfo.unknown) {
          return fail('invalid_media_structure');
        }
        const childElemEnd = childSzInfo.nextPos + childSzInfo.value;
        if (childElemEnd > segLimit) {
          return fail('invalid_media_structure');
        }
        clusterPos = childElemEnd;
        clusterChildren += 1;
      }

      cur = clusterPos;
      topChildren += 1;
      continue;
    }

    const childEnd = szInfo.nextPos + szInfo.value;
    if (childEnd > segLimit) {
      return fail('invalid_media_structure');
    }

    if (stripName) {
      const elemLen = childEnd - cur;
      if (elemLen < 2) {
        return fail('invalid_media_structure');
      }
      voidPatches.push({ start: cur, len: elemLen });
      strippedChunks.push(stripName);
    } else if (idInfo.id === 0x1549A966) {
      hasInfo = true;
    } else if (idInfo.id === 0x1654AE6B) {
      hasTracks = true;
    } else if (idInfo.id === 0x1F43B675) {
      hasCluster = true;
    }

    cur = childEnd;
    topChildren += 1;
  }

  if (!hasInfo || !hasTracks || !hasCluster) {
    return fail('invalid_media_structure');
  }

  if (voidPatches.length === 0) {
    return succeed(bytes, 0, 0, true, strippedChunks);
  }
  const outBytes = bytes.slice();
  for (let i = 0; i < voidPatches.length; i++) {
    if (!writeEbmlVoidInPlace(outBytes, voidPatches[i].start, voidPatches[i].len)) {
      return fail('invalid_media_structure');
    }
  }
  return succeed(outBytes, 0, 0, true, strippedChunks);
}

/**
 * 统一反馈媒体容器安全校验与纯字节无损元数据剥离入口。
 *
 * @param {string} mimeType
 * @param {Uint8Array} bytes
 * @returns {{ ok: boolean, bytes: Uint8Array | null, width: number, height: number, isAnimated: boolean, strippedChunks: string[], error: string }}
 */
export function validateAndSanitizeFeedbackMedia(mimeType, bytes) {
  if (!(bytes instanceof Uint8Array) || bytes.length === 0) {
    return fail('invalid_media_structure');
  }
  const mime = String(mimeType || '').trim().toLowerCase();
  switch (mime) {
    case 'image/png':
      return sanitizePng(bytes);
    case 'image/jpeg':
      return sanitizeJpeg(bytes);
    case 'image/webp':
      return sanitizeWebp(bytes);
    case 'image/gif':
      return sanitizeGif(bytes);
    case 'video/mp4':
      return sanitizeMp4(bytes);
    case 'video/webm':
      return sanitizeWebm(bytes);
    default:
      return fail('invalid_screenshot_format');
  }
}
