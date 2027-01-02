/**
 * check-security-hygiene.mjs — Tools3000 安全与密码学静态左移门禁 (第 17 重门禁)
 *
 * 将 GitHub Secret Scanning 与 CodeQL (rust/hard-coded-cryptographic-value) 最高频命中的
 * 两类风险左移至本地毫秒级拦截，避免推送 20 分钟后才在云端暴露告警或因行号漂移复报：
 *
 *   1. [Rule-S1-HighRiskSecretLiterals] 高危私钥与云/AI 厂商凭据特征零容忍：
 *      - 覆盖 crates/、src/、scripts/、tests/、infra/、packaging/、.github/ 全仓源码与配置
 *        （遵循 .github/secret_scanning.yml 边界，跳过多语言 UI 词典与锁文件）；
 *      - 拦截私钥 PEM 头及常见云厂商/平台密钥连续字面量；
 *      - 脱敏/过滤单元测试如需构造模拟 Token，必须采用词法/运行期拆分（如 Rust `concat!("sk-", "proj-...")`）。
 *
 *   2. [Rule-S2-HardcodedCryptoValues] 密码学/签名原语硬编码字面量左移拦截：
 *      - 扫描全仓 .rs 文件（含生产代码与测试代码），通过词法注释剥离 + 平衡括号实参解析
 *        精准校验 HMAC / AES-GCM / PBKDF2 / 信封加密 / S3 SigV4 / 翻译签名 / WebDAV 传输的
 *        key / secret / salt / nonce / passphrase / password 敏感形参及密钥结构体字段；
 *      - 支持同作用域单跳 `let x = "literal";` 本地变量传播追踪，连同 `concat!(...)` 宏展开亦一并拦截；
 *      - 生产代码须来自 DPAPI/环境变量/随机熵，已知答案测试向量须走合成材料构造器或外置测试夹具。
 *
 *   3. [Rule-S3-SecurityConfigAndKeyFiles] 安全边界配置、私钥文件与 CI 供应链 SHA 锁定守卫：
 *      - 校验 .github/secret_scanning.yml 存在且保持 16 语种词典排除契约；
 *      - 拦截仓库中未经授权提交的 .pem / .key / .p12 / .pfx 私钥文件；
 *      - 校验 .github/workflows/ 与 .github/actions/ 中所有第三方 GitHub Action `uses:` 均锁死 40 位 Commit SHA（防标签投毒）。
 */

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const DEFAULT_REPO_ROOT = path.resolve(__dirname, '..', '..');

const IGNORED_DIRS = new Set([
  'target',
  'node_modules',
  'build',
  'build-x64',
  'build-arm64',
  '.git',
  'dist',
  'out',
  'third_party',
  'vcpkg_installed',
  'Output',
  'deploy_dist',
]);

const SECRET_SCAN_ROOTS = Object.freeze([
  'crates',
  'src',
  'scripts',
  'tests',
  'infra',
  'packaging',
  '.github',
]);

const SECRET_SCAN_EXTS = new Set([
  '.rs',
  '.mjs',
  '.js',
  '.ts',
  '.ps1',
  '.json',
  '.yml',
  '.yaml',
  '.toml',
]);

const FORBIDDEN_KEY_FILE_EXTS = new Set(['.pem', '.key', '.p12', '.pfx']);

const ALLOW_SECRET_RE = /(?:\/\/|#)\s*security-hygiene-allow-secret:\s*\S+/i;
const ALLOW_CRYPTO_RE = /\/\/\s*security-hygiene-allow:\s*\S+/i;

/**
 * Rule-S1 高危凭据/私钥特征表（对标 GitHub Secret Scanning，零容忍连续字面量）
 */
export const HIGH_RISK_SECRET_PATTERNS = Object.freeze([
  {
    id: 'private_key_pem',
    label: 'PEM 私钥头',
    regex: new RegExp(
      `-----BEG` + `IN (?:RSA |EC |DSA |OPENSSH |PGP |ENCRYPTED )?PRIVATE KEY-----`,
      'g'
    ),
  },
  {
    id: 'aws_access_key_id',
    label: 'AWS AccessKey ID',
    regex: /\b(?:AKIA|ASIA)[0-9A-Z]{16}\b/g,
  },
  {
    id: 'aliyun_access_key_id',
    label: '阿里云 AccessKey ID',
    regex: /\bLTAI[A-Za-z0-9]{12,}\b/g,
  },
  {
    id: 'github_token',
    label: 'GitHub PAT / OAuth Token',
    regex: /\b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{16,}\b|\bgithub_pat_[A-Za-z0-9_]{20,}\b/g,
  },
  {
    id: 'google_api_key',
    label: 'Google API Key',
    regex: /\bAIza[0-9A-Za-z_-]{10,}\b/g,
  },
  {
    id: 'openai_or_stripe_key',
    label: 'OpenAI / Stripe Secret Key',
    regex: /\bsk-(?:live|proj|test)-[A-Za-z0-9_-]{8,}\b/g,
  },
  {
    id: 'slack_token',
    label: 'Slack Token',
    regex: /\bxox[baprs]-[A-Za-z0-9-]{10,}\b/g,
  },
  {
    id: 'gitlab_pat',
    label: 'GitLab Personal Access Token',
    regex: /\bglpat-[A-Za-z0-9_-]{16,}\b/g,
  },
]);

/**
 * Rule-S2 密码学与签名敏感调用形参契约表（对标 CodeQL rust/hard-coded-cryptographic-value）
 */
export const CRYPTO_SENSITIVE_CALL_SPECS = Object.freeze([
  { name: 'hmac_sha1_bytes', args: [{ index: 0, role: 'key' }] },
  { name: 'hmac_sha256_bytes', args: [{ index: 0, role: 'key' }] },
  { name: 'hmac_sha256_hex_lower', args: [{ index: 0, role: 'key' }] },
  { name: 'hmac_sha256_raw', args: [{ index: 0, role: 'key' }] },
  { name: 'hmac_sha256_hex', args: [{ index: 0, role: 'key' }] },
  { name: 'HmacSha256::new_from_slice', args: [{ index: 0, role: 'key' }] },
  { name: 'HmacSha1::new_from_slice', args: [{ index: 0, role: 'key' }] },
  { name: 'Aes256Gcm::new', args: [{ index: 0, role: 'key' }] },
  { name: 'Aes256Gcm::new_from_slice', args: [{ index: 0, role: 'key' }] },
  { name: 'pbkdf2_hmac', args: [{ index: 0, role: 'password' }, { index: 1, role: 'salt' }] },
  { name: 'pbkdf2_hmac_array', args: [{ index: 0, role: 'password' }, { index: 1, role: 'salt' }] },
  { name: 'encrypt_envelope', args: [{ index: 1, role: 'passphrase' }] },
  { name: 'decrypt_envelope', args: [{ index: 1, role: 'passphrase' }] },
  { name: 'serialize_backup_wire_bytes', args: [{ index: 2, role: 'passphrase', allowEmpty: true }] },
  { name: 'verify_and_extract_package', args: [{ index: 1, role: 'passphrase', allowEmpty: true }] },
  { name: 'compute_baidu_sign', args: [{ index: 2, role: 'salt' }, { index: 3, role: 'secret' }] },
  { name: 'compute_youdao_sign', args: [{ index: 2, role: 'salt' }, { index: 4, role: 'secret' }] },
  { name: 'build_ali_translate_request', args: [{ index: 4, role: 'nonce' }] },
  { name: 'S3BackupTransport::new', args: [{ index: 5, role: 'secret_access_key' }] },
  { name: 'WebDavBackupTransport::new', args: [{ index: 2, role: 'password' }] },
]);

/**
 * Rule-S2 密码学结构体/对象敏感字段表（直赋非空裸字面量即触发拦截）
 */
const CRYPTO_SENSITIVE_FIELDS = Object.freeze([
  'secret_access_key',
  'api_secret',
]);

// Rule-S2 预过滤快速正则：保留完整命名空间特征词（绝不截断为泛词 `new`），仅对实际出现密码学符号的文件执行完整词法解析
const S2_FAST_PREFILTER_RE = new RegExp(
  [
    ...CRYPTO_SENSITIVE_CALL_SPECS.map((s) =>
      s.name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
    ),
    ...CRYPTO_SENSITIVE_FIELDS.map((f) => f.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')),
  ].join('|')
);

function toRelPosix(repoRoot, absPath) {
  return path.relative(repoRoot, absPath).replace(/\\/g, '/');
}

function walkFiles(dir, predicate, out = []) {
  if (!fs.existsSync(dir)) return out;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (IGNORED_DIRS.has(entry.name)) continue;
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      walkFiles(full, predicate, out);
    } else if (predicate(full, entry.name)) {
      out.push(full);
    }
  }
  return out;
}

function isRuleS1IgnoredRelPath(relPath) {
  const lower = relPath.toLowerCase();
  if (lower.startsWith('i18n/locales/')) return true;
  if (lower.startsWith('resources/locales/native/')) return true;
  if (lower === 'cargo.lock' || lower.endsWith('/package-lock.json')) return true;
  if (lower === 'scripts/gates/check-security-hygiene.mjs') return true;
  return false;
}

/**
 * 剥离 Rust 单行注释与支持嵌套的块注释，保留所有字符串与字节串及全部换行符，确保行号 100% 精准。
 */
export function stripRustCommentsPreserveStrings(source) {
  const chars = [...source];
  const n = chars.length;
  const out = new Array(n);
  let i = 0;

  while (i < n) {
    const ch = chars[i];
    const next = i + 1 < n ? chars[i + 1] : '';

    // 1. 原始字符串 r"..." / r#"..."# / br"..." / br#"..."#
    if (
      (ch === 'r' || (ch === 'b' && next === 'r')) &&
      (i === 0 || !/[A-Za-z0-9_]/.test(chars[i - 1]))
    ) {
      let j = ch === 'b' ? i + 2 : i + 1;
      let hashes = 0;
      while (j < n && chars[j] === '#') {
        hashes += 1;
        j += 1;
      }
      if (j < n && chars[j] === '"') {
        for (let k = i; k <= j; k++) out[k] = chars[k];
        i = j + 1;
        while (i < n) {
          out[i] = chars[i];
          if (chars[i] === '"') {
            let matched = 0;
            while (matched < hashes && i + 1 + matched < n && chars[i + 1 + matched] === '#') {
              matched += 1;
            }
            if (matched === hashes) {
              for (let k = 1; k <= hashes; k++) out[i + k] = chars[i + k];
              i += 1 + hashes;
              break;
            }
          }
          i += 1;
        }
        continue;
      }
    }

    // 2. 普通字符串 "..." 或字节串 b"..."
    if (ch === '"' || (ch === 'b' && next === '"' && (i === 0 || !/[A-Za-z0-9_]/.test(chars[i - 1])))) {
      if (ch === 'b') {
        out[i] = chars[i];
        i += 1;
      }
      out[i] = chars[i];
      i += 1;
      while (i < n) {
        out[i] = chars[i];
        if (chars[i] === '\\' && i + 1 < n) {
          i += 1;
          out[i] = chars[i];
          i += 1;
          continue;
        }
        if (chars[i] === '"') {
          i += 1;
          break;
        }
        i += 1;
      }
      continue;
    }

    // 3. 字符字面量 'a' / '\n'（注意区分生命周期 'static）
    if (ch === '\'' && i + 2 < n) {
      if (chars[i + 1] === '\\') {
        let j = i + 2;
        while (j < n && j < i + 10 && chars[j] !== '\'' && chars[j] !== '\n') j += 1;
        if (j < n && chars[j] === '\'') {
          for (let k = i; k <= j; k++) out[k] = chars[k];
          i = j + 1;
          continue;
        }
      } else if (chars[i + 2] === '\'') {
        out[i] = chars[i];
        out[i + 1] = chars[i + 1];
        out[i + 2] = chars[i + 2];
        i += 3;
        continue;
      }
    }

    // 4. 单行注释 //
    if (ch === '/' && next === '/') {
      while (i < n && chars[i] !== '\n') {
        out[i] = ' ';
        i += 1;
      }
      continue;
    }

    // 5. 嵌套块注释 /* ... */
    if (ch === '/' && next === '*') {
      let depth = 1;
      out[i] = ' ';
      out[i + 1] = ' ';
      i += 2;
      while (i < n && depth > 0) {
        if (chars[i] === '/' && i + 1 < n && chars[i + 1] === '*') {
          depth += 1;
          out[i] = ' ';
          out[i + 1] = ' ';
          i += 2;
        } else if (chars[i] === '*' && i + 1 < n && chars[i + 1] === '/') {
          depth -= 1;
          out[i] = ' ';
          out[i + 1] = ' ';
          i += 2;
        } else {
          out[i] = chars[i] === '\n' ? '\n' : ' ';
          i += 1;
        }
      }
      continue;
    }

    out[i] = ch;
    i += 1;
  }

  return out.join('');
}

function lineNumberAt(text, offset) {
  let line = 1;
  for (let i = 0; i < offset && i < text.length; i++) {
    if (text[i] === '\n') line += 1;
  }
  return line;
}

function hasInlineAllowComment(rawLines, lineNum, allowRegex) {
  const idx = lineNum - 1;
  if (idx >= 0 && idx < rawLines.length && allowRegex.test(rawLines[idx])) return true;
  if (idx - 1 >= 0 && idx - 1 < rawLines.length && allowRegex.test(rawLines[idx - 1])) return true;
  return false;
}

/**
 * 从左括号 `openParenIdx` 开始提取平衡括号内的顶层实参列表（支持嵌套调用、结构体、字符串与原始字符串）
 */
function extractBalancedCallArgs(code, openParenIdx) {
  if (code[openParenIdx] !== '(') return null;
  const args = [];
  let depthParen = 0;
  let depthBracket = 0;
  let depthBrace = 0;
  let argStart = openParenIdx + 1;
  let i = openParenIdx + 1;
  const n = code.length;

  while (i < n) {
    const ch = code[i];
    const next = i + 1 < n ? code[i + 1] : '';

    // 跳过原始字符串
    if ((ch === 'r' || (ch === 'b' && next === 'r')) && (i === 0 || !/[A-Za-z0-9_]/.test(code[i - 1]))) {
      let j = ch === 'b' ? i + 2 : i + 1;
      let hashes = 0;
      while (j < n && code[j] === '#') {
        hashes += 1;
        j += 1;
      }
      if (j < n && code[j] === '"') {
        i = j + 1;
        while (i < n) {
          if (code[i] === '"') {
            let m = 0;
            while (m < hashes && i + 1 + m < n && code[i + 1 + m] === '#') m += 1;
            if (m === hashes) {
              i += 1 + hashes;
              break;
            }
          }
          i += 1;
        }
        continue;
      }
    }

    // 跳过普通字符串 / 字节串
    if (ch === '"') {
      i += 1;
      while (i < n) {
        if (code[i] === '\\') {
          i += 2;
          continue;
        }
        if (code[i] === '"') {
          i += 1;
          break;
        }
        i += 1;
      }
      continue;
    }

    if (ch === '(') depthParen += 1;
    else if (ch === ')') {
      if (depthParen === 0 && depthBracket === 0 && depthBrace === 0) {
        const tail = code.slice(argStart, i).trim();
        if (tail.length > 0 || args.length > 0) {
          if (tail.length > 0) args.push({ text: tail, offset: argStart });
        }
        return { args, closeIdx: i };
      }
      depthParen = Math.max(0, depthParen - 1);
    } else if (ch === '[') depthBracket += 1;
    else if (ch === ']') depthBracket = Math.max(0, depthBracket - 1);
    else if (ch === '{') depthBrace += 1;
    else if (ch === '}') depthBrace = Math.max(0, depthBrace - 1);
    else if (ch === ',' && depthParen === 0 && depthBracket === 0 && depthBrace === 0) {
      args.push({ text: code.slice(argStart, i).trim(), offset: argStart });
      argStart = i + 1;
    }

    i += 1;
  }
  return null;
}

/**
 * 剥离外层引用、括号及常见转换方法（.as_bytes() / .to_string() / .to_owned() / .into() / String::from(...)）
 */
function unwrapRustValueExpr(expr) {
  let s = expr.trim();
  let changed = true;
  while (changed) {
    changed = false;
    // 剥离外层 & / &mut
    if (/^&(?:mut\s+)?/.test(s)) {
      s = s.replace(/^&(?:mut\s+)?/, '').trim();
      changed = true;
      continue;
    }
    // 剥离包裹整段表达式的外层圆括号
    if (s.startsWith('(') && s.endsWith(')')) {
      const inner = extractBalancedCallArgs(s, 0);
      if (inner && inner.closeIdx === s.length - 1) {
        s = s.slice(1, -1).trim();
        changed = true;
        continue;
      }
    }
    // 剥离尾随 .as_bytes() / .to_string() / .to_owned() / .into() / .clone() / .as_str()
    const suffixMatch = s.match(/^(.*)\.(?:as_bytes|to_string|to_owned|into|clone|as_str)\s*\(\s*\)$/s);
    if (suffixMatch) {
      s = suffixMatch[1].trim();
      changed = true;
      continue;
    }
    // 剥离 String::from(...) / Vec::from(...) / Box::from(...)
    const fromMatch = s.match(/^(?:String|Vec|Box|Cow)::from\s*\(([\s\S]*)\)$/);
    if (fromMatch) {
      s = fromMatch[1].trim();
      changed = true;
    }
  }
  return s;
}

/**
 * 判断 Rust 实参表达式是否为直接硬编码的字符串/字节/数组/concat! 密码学字面量
 */
export function classifyHardcodedCryptoLiteral(expr, { allowEmpty = false } = {}) {
  const core = unwrapRustValueExpr(expr);
  if (!core) return null;

  // 1. 普通字符串字面量 "..." 或字节串 b"..."
  const strMatch = core.match(/^b?"((?:\\.|[^"\\])*)"$/s);
  if (strMatch) {
    if (allowEmpty && strMatch[1].length === 0) return null;
    return { kind: 'string_literal', preview: core.slice(0, 48) };
  }

  // 2. 原始字符串 r"..." / r#"..."# / br#"..."#
  const rawMatch = core.match(/^b?r(#*)"([\s\S]*)"\1$/);
  if (rawMatch) {
    if (allowEmpty && rawMatch[2].length === 0) return null;
    return { kind: 'raw_string_literal', preview: core.slice(0, 48) };
  }

  // 3. concat!(...) 编译期字面量宏（CodeQL 会穿透展开为静态字面量）
  if (/^concat!\s*\([\s\S]*\)$/.test(core)) {
    return { kind: 'concat_macro_literal', preview: core.slice(0, 48) };
  }

  // 4. 固定字节数组字面量 [0u8; 32] / [0x11, 0x22, ...]
  if (/^\[(?:\s*(?:0x[0-9a-fA-F_]+|[0-9_]+)(?:u8)?\s*(?:;|,)?\s*)+\]$/.test(core)) {
    return { kind: 'byte_array_literal', preview: core.slice(0, 48) };
  }

  return null;
}

/**
 * 收集文件内简单 `let [mut] ident = <hardcoded literal>;` 绑定，用于单跳别名追踪
 */
function collectLocalLiteralBindings(strippedCode) {
  const bindings = new Map(); // name -> Array<{ offset, kind, preview }>
  const letRe = /\blet\s+(?:mut\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*(?::[^=;]+)?=\s*([^;]+);/g;
  let m;
  while ((m = letRe.exec(strippedCode)) !== null) {
    const varName = m[1];
    const rhs = m[2].trim();
    const lit = classifyHardcodedCryptoLiteral(rhs, { allowEmpty: false });
    if (!bindings.has(varName)) bindings.set(varName, []);
    bindings.get(varName).push({
      offset: m.index,
      isLiteral: Boolean(lit),
      lit,
    });
  }
  return bindings;
}

function resolveIdentifierToLocalLiteral(expr, callOffset, localBindings) {
  const core = unwrapRustValueExpr(expr);
  if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(core)) return null;
  const entries = localBindings.get(core);
  if (!entries || entries.length === 0) return null;
  let latest = null;
  for (const e of entries) {
    if (e.offset < callOffset) {
      latest = e;
    } else {
      break;
    }
  }
  if (!latest || !latest.isLiteral) return null;
  // 限制在同一函数近似窗口内（<= 3000 字符），避免跨函数同名变量误报
  if (callOffset - latest.offset > 3000) return null;
  return {
    kind: `local_var_${latest.lit.kind}`,
    preview: `${core} = ${latest.lit.preview}`,
  };
}

/**
 * Rule-S1: 扫描单文件是否含高危私钥/云厂商凭据连续字面量
 */
export function scanFileRuleS1Secrets(relPath, content) {
  const violations = [];
  if (isRuleS1IgnoredRelPath(relPath)) return violations;
  const lines = content.split(/\r?\n/);

  for (let i = 0; i < lines.length; i++) {
    const lineText = lines[i];
    const lineNum = i + 1;
    if (hasInlineAllowComment(lines, lineNum, ALLOW_SECRET_RE)) continue;

    for (const pat of HIGH_RISK_SECRET_PATTERNS) {
      pat.regex.lastIndex = 0;
      const match = pat.regex.exec(lineText);
      if (match) {
        const redactedMatch =
          match[0].length > 12
            ? `${match[0].slice(0, 6)}...${match[0].slice(-3)}`
            : match[0];
        violations.push({
          rule: 'Rule-S1-HighRiskSecretLiterals',
          file: relPath,
          line: lineNum,
          patternId: pat.id,
          message: `${relPath}:${lineNum} [Rule-S1/${pat.id}] 检测到疑似高危${pat.label}连续字面量 (${redactedMatch})；生产代码必须接入 DPAPI/环境变量，脱敏单测请改用分段拼接（如 concat!("sk-", "proj-...")）。`,
        });
      }
    }
  }
  return violations;
}

/**
 * Rule-S2: 扫描单个 Rust 源文件是否存在流向密码学/签名敏感形参或密钥字段的硬编码字面量
 */
export function scanRustFileRuleS2CryptoLiterals(relPath, source) {
  if (!S2_FAST_PREFILTER_RE.test(source)) return [];
  const violations = [];
  const rawLines = source.split(/\r?\n/);
  const stripped = stripRustCommentsPreserveStrings(source);
  const localBindings = collectLocalLiteralBindings(stripped);

  // 1) 校验密码学与签名敏感调用实参
  for (const spec of CRYPTO_SENSITIVE_CALL_SPECS) {
    const escaped = spec.name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    const callRe = new RegExp(`(?<![A-Za-z0-9_:])(?:[A-Za-z0-9_]+::)*${escaped}(?:\\s*::\\s*<[^>]+>)?\\s*\\(`, 'g');
    let m;
    while ((m = callRe.exec(stripped)) !== null) {
      // 跳过函数定义 `fn compute_baidu_sign(`
      const prefixWindow = stripped.slice(Math.max(0, m.index - 16), m.index);
      if (/\bfn\s+$/.test(prefixWindow)) continue;

      const openParenIdx = m.index + m[0].length - 1;
      const parsed = extractBalancedCallArgs(stripped, openParenIdx);
      if (!parsed) continue;

      for (const argSpec of spec.args) {
        if (argSpec.index >= parsed.args.length) continue;
        const arg = parsed.args[argSpec.index];
        const argLine = lineNumberAt(stripped, arg.offset);
        if (hasInlineAllowComment(rawLines, argLine, ALLOW_CRYPTO_RE)) continue;

        const directLit = classifyHardcodedCryptoLiteral(arg.text, {
          allowEmpty: Boolean(argSpec.allowEmpty),
        });
        const aliasLit = directLit
          ? null
          : resolveIdentifierToLocalLiteral(arg.text, m.index, localBindings);
        const hit = directLit || aliasLit;
        if (hit) {
          violations.push({
            rule: 'Rule-S2-HardcodedCryptoValues',
            file: relPath,
            line: argLine,
            symbol: spec.name,
            role: argSpec.role,
            message: `${relPath}:${argLine} [Rule-S2/${spec.name}#${argSpec.role}] 禁止将硬编码字面量 (${hit.preview}) 直接传入密码学/签名敏感参数（会触发 CodeQL rust/hard-coded-cryptographic-value）；生产请读取运行期凭据，单元测试请使用 synthetic_test_material(...) 或外置测试向量夹具。`,
          });
        }
      }
    }
  }

  // 2) 校验密码学密钥结构体字段直赋字面量（如 secret_access_key: "..." / .secret_access_key = "..."）
  for (const fieldName of CRYPTO_SENSITIVE_FIELDS) {
    const structFieldRe = new RegExp(
      `(?<![A-Za-z0-9_.])${fieldName}\\s*:\\s*([^,}\\n]+)`,
      'g'
    );
    let m;
    while ((m = structFieldRe.exec(stripped)) !== null) {
      const valExpr = m[1].trim();
      // 排除结构体字段类型声明（如 `pub secret_access_key: String`）
      if (/^(?:pub\s+)?(?:String|&'static|&str|Option<|Vec<|Zeroizing<)/.test(valExpr)) continue;
      const lineNum = lineNumberAt(stripped, m.index);
      if (hasInlineAllowComment(rawLines, lineNum, ALLOW_CRYPTO_RE)) continue;

      const directLit = classifyHardcodedCryptoLiteral(valExpr, { allowEmpty: true });
      const aliasLit = directLit
        ? null
        : resolveIdentifierToLocalLiteral(valExpr, m.index, localBindings);
      const hit = directLit || aliasLit;
      if (hit) {
        violations.push({
          rule: 'Rule-S2-HardcodedCryptoValues',
          file: relPath,
          line: lineNum,
          symbol: fieldName,
          role: 'field',
          message: `${relPath}:${lineNum} [Rule-S2/${fieldName}] 禁止在结构体字面量中直接硬编码密码学密钥字段 (${hit.preview})；请改用运行期凭据或 synthetic_test_material(...)。`,
        });
      }
    }

    const assignRe = new RegExp(`\\.${fieldName}\\s*=\\s*([^;]+);`, 'g');
    while ((m = assignRe.exec(stripped)) !== null) {
      const valExpr = m[1].trim();
      const lineNum = lineNumberAt(stripped, m.index);
      if (hasInlineAllowComment(rawLines, lineNum, ALLOW_CRYPTO_RE)) continue;

      const directLit = classifyHardcodedCryptoLiteral(valExpr, { allowEmpty: true });
      const aliasLit = directLit
        ? null
        : resolveIdentifierToLocalLiteral(valExpr, m.index, localBindings);
      const hit = directLit || aliasLit;
      if (hit) {
        violations.push({
          rule: 'Rule-S2-HardcodedCryptoValues',
          file: relPath,
          line: lineNum,
          symbol: fieldName,
          role: 'assign',
          message: `${relPath}:${lineNum} [Rule-S2/.${fieldName}] 禁止向密码学密钥字段直接赋硬编码字面量 (${hit.preview})；请改用运行期凭据或 synthetic_test_material(...)。`,
        });
      }
    }
  }

  return violations;
}

/**
 * Rule-S3: 安全边界配置与私钥文件自洽守卫
 */
export function auditRuleS3SecurityConfigAndKeyFiles(repoRoot) {
  const violations = [];

  const secretScanCfg = path.join(repoRoot, '.github', 'secret_scanning.yml');
  if (!fs.existsSync(secretScanCfg)) {
    violations.push({
      rule: 'Rule-S3-SecurityConfigAndKeyFiles',
      file: '.github/secret_scanning.yml',
      line: 1,
      message: '.github/secret_scanning.yml 缺失：必须保留多语言词典目录防误报配置。',
    });
  } else {
    const cfgText = fs.readFileSync(secretScanCfg, 'utf8');
    for (const requiredPath of ['i18n/locales/**', 'resources/locales/native/**']) {
      if (!cfgText.includes(requiredPath)) {
        violations.push({
          rule: 'Rule-S3-SecurityConfigAndKeyFiles',
          file: '.github/secret_scanning.yml',
          line: 1,
          message: `.github/secret_scanning.yml 缺失必需排除路径 "${requiredPath}"，会导致多语言词典触发 Secret Scanning 误报。`,
        });
      }
    }
  }

  for (const rootDir of [...SECRET_SCAN_ROOTS, 'resources']) {
    const absDir = path.join(repoRoot, rootDir);
    const keyFiles = walkFiles(absDir, (_full, name) =>
      FORBIDDEN_KEY_FILE_EXTS.has(path.extname(name).toLowerCase())
    );
    for (const kf of keyFiles) {
      const rel = toRelPosix(repoRoot, kf);
      violations.push({
        rule: 'Rule-S3-SecurityConfigAndKeyFiles',
        file: rel,
        line: 1,
        message: `${rel} [Rule-S3] 禁止在仓库受控目录提交私钥/证书归档文件 (${path.extname(kf)})。`,
      });
    }
  }

  // 校验所有 GitHub Workflows 与 Composite Actions 中的第三方 uses: 均锁死 40 位完整 Commit SHA
  const ghYamlDirs = [
    path.join(repoRoot, '.github', 'workflows'),
    path.join(repoRoot, '.github', 'actions'),
  ];
  const usesLineRe = /^\s*(?:-\s*)?uses:\s*['"]?([^\s'"#]+)['"]?/;
  const pinnedShaRe = /@[0-9a-f]{40}$/i;
  for (const dir of ghYamlDirs) {
    const ymlFiles = walkFiles(dir, (_full, name) => {
      const ext = path.extname(name).toLowerCase();
      return ext === '.yml' || ext === '.yaml';
    });
    for (const yf of ymlFiles) {
      const rel = toRelPosix(repoRoot, yf);
      const lines = fs.readFileSync(yf, 'utf8').split(/\r?\n/);
      for (let i = 0; i < lines.length; i += 1) {
        const line = lines[i];
        if (line.trimStart().startsWith('#')) continue;
        const m = usesLineRe.exec(line);
        if (!m) continue;
        const target = m[1];
        // 允许仓库内局部 Composite Action (`./.github/actions/...`) 或 Docker 显式 digest
        if (target.startsWith('./') || target.startsWith('docker://')) continue;
        if (!pinnedShaRe.test(target)) {
          violations.push({
            rule: 'Rule-S3-SecurityConfigAndKeyFiles',
            file: rel,
            line: i + 1,
            message: `${rel}:${i + 1} [Rule-S3] 第三方 GitHub Action "${target}" 必须锁死 40 位完整 Commit SHA（严禁使用可变 Tag 如 @v4，防供应链标签投毒）。`,
          });
        }
      }
    }
  }

  return violations;
}

/**
 * 仓库级完整安全与密码学卫生静态审计入口
 */
export function runSecurityHygieneAudit(repoRoot = DEFAULT_REPO_ROOT) {
  const startMs = Date.now();
  const s1Violations = [];
  const s2Violations = [];
  let scannedSecretFiles = 0;
  let scannedRustFiles = 0;

  for (const rootDir of SECRET_SCAN_ROOTS) {
    const absDir = path.join(repoRoot, rootDir);
    const files = walkFiles(absDir, (_full, name) =>
      SECRET_SCAN_EXTS.has(path.extname(name).toLowerCase())
    );
    for (const absPath of files) {
      const relPath = toRelPosix(repoRoot, absPath);
      const content = fs.readFileSync(absPath, 'utf8');
      scannedSecretFiles += 1;
      s1Violations.push(...scanFileRuleS1Secrets(relPath, content));

      if (relPath.endsWith('.rs')) {
        scannedRustFiles += 1;
        s2Violations.push(...scanRustFileRuleS2CryptoLiterals(relPath, content));
      }
    }
  }

  const s3Violations = auditRuleS3SecurityConfigAndKeyFiles(repoRoot);
  const allViolations = [...s1Violations, ...s2Violations, ...s3Violations];

  return {
    passed: allViolations.length === 0,
    elapsedMs: Date.now() - startMs,
    scannedSecretFiles,
    scannedRustFiles,
    s1Count: s1Violations.length,
    s2Count: s2Violations.length,
    s3Count: s3Violations.length,
    violations: allViolations,
  };
}

function main() {
  const res = runSecurityHygieneAudit(DEFAULT_REPO_ROOT);
  if (!res.passed) {
    console.error(
      `[ERROR] 安全与密码学左移静态门禁拦截 ${res.violations.length} 项违规 ` +
      `(S1高危凭据=${res.s1Count}, S2密码学硬编码=${res.s2Count}, S3配置/私钥文件=${res.s3Count}):`
    );
    for (const v of res.violations) {
      console.error(`  - ${v.message}`);
    }
    process.exit(1);
  }
  console.log(
    `[OK] 安全与密码学左移静态门禁通过 (${res.elapsedMs}ms): ` +
    `S1高危凭据=${res.scannedSecretFiles}文件(0违规), ` +
    `S2密码学字面量=${res.scannedRustFiles}Rust文件(0违规), ` +
    `S3安全边界与私钥文件=OK`
  );
}

const invokedAsMain =
  process.argv[1] &&
  path.resolve(process.argv[1]).toLowerCase() === path.resolve(__filename).toLowerCase();
if (invokedAsMain) {
  main();
}
