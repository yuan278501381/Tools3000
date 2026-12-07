/**
 * Tools3000 Search Sidecar Calculator Engine (Zero-eval, Offline, Strict Grammar)
 *
 * 设计铁律:
 * 1. 严禁使用 eval / new Function，采用纯手写递归下降解析器，绝对零代码注入风险。
 * 2. 严格全串文法校验：绝不把通配符 (*.pdf / 2*3.txt)、日期 (2026-12-03)、IP、版本号、
 *    路径或单个纯数字误判为算式，与文件搜索和全文检索 100% 零冲突共存。
 * 3. 十进制精度纠偏：消除 IEEE-754 尾差 (如 0.1 + 0.2 = 0.3)，并支持程序员进制与离线常用单位换算。
 */

export interface CalculatorBaseFormats {
  dec: string;
  hex: string;
  bin: string;
}

export interface CalculatorResult {
  /** 规范化后用于展示的输入表达式 */
  expression: string;
  /** 面向阅读的展示值（带单位或千分位格式） */
  displayValue: string;
  /** 面向一键复制的纯净值（可直接粘贴到 Excel / 代码 / 计算工具） */
  copyValue: string;
  /** 完整等式文本（Shift+Enter 或副按钮复制） */
  equationText: string;
  /** 是否由显式 "=" 前缀触发 */
  explicitEquals: boolean;
  /** 命中类型：算术 / 进制转换 / 单位换算 */
  kind: 'arithmetic' | 'radix' | 'unit';
  /** 可选：整数进制辅助胶囊（仅在进制表达式或显式进制转换时附带） */
  bases?: CalculatorBaseFormats;
}

export interface EvaluateCalculatorOptions {
  /** 在纯内容搜索模式下，仅允许显式 "=" 前缀触发，彻底不干扰代码/文档全文检索 */
  requireExplicitEquals?: boolean;
}

const SEARCH_SCOPE_PREFIX_RE = /^(?:ext|extension|path|parent|p|in|folder|dir|file|size|dm|dc|content|b|bm|app|cmd|len|width|height|author|artist|album|title):/i;
const DATE_LITERAL_RE = /^\d{4}[-/.]\d{1,2}[-/.]\d{1,2}$/;
const TIME_LITERAL_RE = /^\d{1,2}:\d{2}(?::\d{2})?$/;
const IP_OR_VERSION_RE = /^v?\d+\.\d+\.\d+(?:\.\d+)?$/i;
const PLAIN_NUMBER_RE = /^[+-]?(?:\d+(?:\.\d+)?|\.\d+)$/;

function normalizeExpressionInput(raw: string): string {
  return raw
    .replace(/\uFF0B/g, '+')
    .replace(/[\uFF0D\u2212\u2013\u2014]/g, '-')
    .replace(/[\u00D7\uFF0A]/g, '*')
    .replace(/[\u00F7\uFF0F]/g, '/')
    .replace(/\uFF08/g, '(')
    .replace(/\uFF09/g, ')')
    .replace(/\uFF1D/g, '=')
    .replace(/\uFF05/g, '%')
    .replace(/\uFF0C/g, ',')
    .replace(/\u3000/g, ' ')
    .trim();
}

function cleanFloat(value: number): number {
  if (!Number.isFinite(value)) return value;
  if (Math.abs(value) < 1e-13) return 0;
  return Number(value.toPrecision(12));
}

function formatNumberStrings(rawValue: number): { display: string; copy: string } | null {
  if (!Number.isFinite(rawValue)) return null;
  const cleaned = cleanFloat(rawValue);
  if (!Number.isFinite(cleaned)) return null;

  const absVal = Math.abs(cleaned);
  if (absVal !== 0 && (absVal >= 1e15 || absVal < 1e-7)) {
    const expStr = cleaned.toExponential(6).replace(/\.?0+e/, 'e');
    return { display: expStr, copy: expStr };
  }

  const copy = Object.is(cleaned, -0) ? '0' : String(cleaned);
  const [intPart, fracPart] = copy.split('.');
  const isNeg = intPart.startsWith('-');
  const digits = isNeg ? intPart.slice(1) : intPart;
  const groupedInt =
    digits.length >= 5
      ? digits.replace(/\B(?=(\d{3})+(?!\d))/g, ',')
      : digits;
  const display = `${isNeg ? '-' : ''}${groupedInt}${fracPart ? `.${fracPart}` : ''}`;
  return { display, copy };
}

function formatBaseRepresentations(value: number): CalculatorBaseFormats | undefined {
  if (!Number.isFinite(value) || !Number.isInteger(value)) return undefined;
  if (value < 0 || value > 0xFFFFFFFF) return undefined;
  const uintVal = value >>> 0;
  return {
    dec: String(uintVal),
    hex: `0x${uintVal.toString(16).toUpperCase()}`,
    bin: `0b${uintVal.toString(2)}`,
  };
}

// ── 词法分析器 ────────────────────────────────────────────────────────────────

type TokenType = 'number' | 'ident' | 'op' | 'lparen' | 'rparen' | 'comma' | 'percent' | 'eof';

interface Token {
  type: TokenType;
  value: string;
  numValue?: number;
  isRadixLiteral?: boolean;
}

const KNOWN_CONSTANTS: Record<string, number> = {
  pi: Math.PI,
  tau: Math.PI * 2,
  e: Math.E,
};

const KNOWN_FUNCTIONS = new Set([
  'sqrt',
  'cbrt',
  'abs',
  'sign',
  'round',
  'floor',
  'ceil',
  'trunc',
  'sin',
  'cos',
  'tan',
  'asin',
  'acos',
  'atan',
  'atan2',
  'sinh',
  'cosh',
  'tanh',
  'exp',
  'log',
  'log2',
  'log10',
  'ln',
  'pow',
  'min',
  'max',
]);

interface TokenizeResult {
  tokens: Token[];
  hasOperatorOrFunc: boolean;
  hasRadixLiteral: boolean;
}

function tokenizeArithmetic(input: string): TokenizeResult | null {
  const tokens: Token[] = [];
  let i = 0;
  const n = input.length;
  let hasOperatorOrFunc = false;
  let hasRadixLiteral = false;

  while (i < n) {
    const ch = input[i];
    if (ch === ' ' || ch === '\t') {
      i += 1;
      continue;
    }

    // 进制字面量: 0xFF, 0b1010, 0o755
    if (ch === '0' && i + 1 < n && (input[i + 1] === 'x' || input[i + 1] === 'X' || input[i + 1] === 'b' || input[i + 1] === 'B' || input[i + 1] === 'o' || input[i + 1] === 'O')) {
      const prefix = input[i + 1].toLowerCase();
      let j = i + 2;
      const radix = prefix === 'x' ? 16 : prefix === 'b' ? 2 : 8;
      const digitRe = prefix === 'x' ? /[0-9a-fA-F_]/ : prefix === 'b' ? /[01_]/ : /[0-7_]/;
      while (j < n && digitRe.test(input[j])) j += 1;
      const rawDigits = input.slice(i + 2, j).replace(/_/g, '');
      if (!rawDigits) return null;
      // 若紧跟非法字母/小数点（如文件名 0x12g.txt），直接拒绝
      if (j < n && /[a-zA-Z0-9._]/.test(input[j])) return null;
      const parsed = Number.parseInt(rawDigits, radix);
      if (!Number.isSafeInteger(parsed)) return null;
      tokens.push({ type: 'number', value: input.slice(i, j), numValue: parsed, isRadixLiteral: true });
      hasRadixLiteral = true;
      i = j;
      continue;
    }

    // 十进制数字（支持小数与科学计数如 1.5e3）
    if ((ch >= '0' && ch <= '9') || (ch === '.' && i + 1 < n && input[i + 1] >= '0' && input[i + 1] <= '9')) {
      let j = i;
      let dotCount = 0;
      while (j < n && ((input[j] >= '0' && input[j] <= '9') || input[j] === '.')) {
        if (input[j] === '.') {
          dotCount += 1;
          if (dotCount > 1) return null;
        }
        j += 1;
      }
      // 科学计数法指数（如 1e6, 2.5e-3）
      if (j < n && (input[j] === 'e' || input[j] === 'E')) {
        let k = j + 1;
        if (k < n && (input[k] === '+' || input[k] === '-')) k += 1;
        const expStart = k;
        while (k < n && input[k] >= '0' && input[k] <= '9') k += 1;
        if (k > expStart) {
          j = k;
        }
      }
      const numStr = input.slice(i, j);
      const numVal = Number(numStr);
      if (!Number.isFinite(numVal)) return null;
      tokens.push({ type: 'number', value: numStr, numValue: numVal });
      i = j;
      continue;
    }

    // 标识符（仅允许白名单常量与函数名，含 log2/log10/atan2 等带数字科学函数；任何文件名/普通英文单词立即拒绝）
    if ((ch >= 'a' && ch <= 'z') || (ch >= 'A' && ch <= 'Z')) {
      let j = i;
      while (j < n && ((input[j] >= 'a' && input[j] <= 'z') || (input[j] >= 'A' && input[j] <= 'Z'))) {
        j += 1;
      }
      const digitsStart = j;
      while (j < n && input[j] >= '0' && input[j] <= '9') {
        j += 1;
      }
      const hasTrailingDigits = j > digitsStart;
      // 若后续紧跟字母/点/下划线（例如 log2file, v2.1, exp_1），直接拒绝防文件名误判
      if (j < n && /[a-zA-Z._]/.test(input[j])) return null;
      const ident = input.slice(i, j).toLowerCase();
      if (hasTrailingDigits) {
        // 带数字的标识仅允许白名单科学函数，且其后必须紧跟 '('，防止 v2 / log2 等搜索词被误判
        if (!KNOWN_FUNCTIONS.has(ident)) return null;
        let k = j;
        while (k < n && (input[k] === ' ' || input[k] === '\t')) k += 1;
        if (k >= n || input[k] !== '(') return null;
      } else if (!(ident in KNOWN_CONSTANTS) && !KNOWN_FUNCTIONS.has(ident)) {
        return null;
      }
      if (KNOWN_FUNCTIONS.has(ident)) {
        hasOperatorOrFunc = true;
      }
      tokens.push({ type: 'ident', value: ident });
      i = j;
      continue;
    }

    if (ch === '*' && i + 1 < n && input[i + 1] === '*') {
      tokens.push({ type: 'op', value: '^' });
      hasOperatorOrFunc = true;
      i += 2;
      continue;
    }

    if (ch === '+' || ch === '-' || ch === '*' || ch === '/' || ch === '^') {
      tokens.push({ type: 'op', value: ch });
      hasOperatorOrFunc = true;
      i += 1;
      continue;
    }

    if (ch === '%') {
      tokens.push({ type: 'percent', value: '%' });
      hasOperatorOrFunc = true;
      i += 1;
      continue;
    }

    if (ch === '(') {
      tokens.push({ type: 'lparen', value: '(' });
      i += 1;
      continue;
    }
    if (ch === ')') {
      tokens.push({ type: 'rparen', value: ')' });
      i += 1;
      continue;
    }
    if (ch === ',') {
      tokens.push({ type: 'comma', value: ',' });
      i += 1;
      continue;
    }

    // 任意其它字符（斜杠外路径、中文、引号、问号、冒号等）直接拒绝
    return null;
  }

  tokens.push({ type: 'eof', value: '' });
  return { tokens, hasOperatorOrFunc, hasRadixLiteral };
}

// ── 递归下降求值器 ────────────────────────────────────────────────────────────

class ArithmeticParser {
  private pos = 0;
  private readonly tokens: Token[];

  constructor(tokens: Token[]) {
    this.tokens = tokens;
  }

  private peek(): Token {
    return this.tokens[this.pos];
  }

  private consume(): Token {
    const t = this.tokens[this.pos];
    this.pos += 1;
    return t;
  }

  parseAll(): number | null {
    const val = this.parseAddSub();
    if (val === null || this.peek().type !== 'eof') return null;
    return val;
  }

  private parseAddSub(): number | null {
    const first = this.parseMulDiv();
    if (first === null) return null;
    let left: number = first;

    while (this.peek().type === 'op' && (this.peek().value === '+' || this.peek().value === '-')) {
      const op = this.consume().value;
      const rightStart = this.pos;
      const right = this.parseMulDiv();
      if (right === null) return null;

      // 财务直觉百分比：200 + 15% => 200 + 200 * 0.15 = 230；200 - 15% => 170
      const rightConsumedPercent =
        this.pos > rightStart && this.tokens[this.pos - 1].type === 'percent' &&
        (this.pos - rightStart === 2 || (this.pos - rightStart === 3 && this.tokens[rightStart].type === 'op'));
      const effectiveRight: number = rightConsumedPercent ? left * right : right;
      left = op === '+' ? left + effectiveRight : left - effectiveRight;
    }
    return left;
  }

  private canStartImplicitMul(tok: Token): boolean {
    return tok.type === 'lparen' || tok.type === 'ident';
  }

  private parseMulDiv(): number | null {
    let left = this.parsePower();
    if (left === null) return null;

    while (true) {
      const tok = this.peek();
      if (tok.type === 'op' && (tok.value === '*' || tok.value === '/')) {
        const op = this.consume().value;
        const right = this.parsePower();
        if (right === null) return null;
        if (op === '/') {
          if (right === 0) return null;
          left = left / right;
        } else {
          left = left * right;
        }
        continue;
      }
      // 中缀取模（仅当 % 后面紧跟可开启运算数的 token，而非后缀百分号）
      if (tok.type === 'percent') {
        const nextTok = this.tokens[this.pos + 1];
        if (
          nextTok &&
          (nextTok.type === 'number' ||
            nextTok.type === 'ident' ||
            nextTok.type === 'lparen' ||
            (nextTok.type === 'op' && (nextTok.value === '+' || nextTok.value === '-')))
        ) {
          this.consume();
          const right = this.parsePower();
          if (right === null || right === 0) return null;
          left = left % right;
          continue;
        }
      }
      // 隐式乘号：如 2(3+4) 或 2pi 或 (1+2)(3+4)
      if (this.canStartImplicitMul(tok)) {
        const right = this.parsePower();
        if (right === null) return null;
        left = left * right;
        continue;
      }
      break;
    }
    return left;
  }

  private parsePower(): number | null {
    let base = this.parseUnary();
    if (base === null) return null;

    if (this.peek().type === 'op' && this.peek().value === '^') {
      this.consume();
      const exp = this.parsePower(); // 右结合: 2^3^2 = 512
      if (exp === null) return null;
      const out = Math.pow(base, exp);
      if (!Number.isFinite(out)) return null;
      base = out;
    }
    return base;
  }

  private parseUnary(): number | null {
    if (this.peek().type === 'op' && (this.peek().value === '+' || this.peek().value === '-')) {
      const op = this.consume().value;
      const val = this.parseUnary();
      if (val === null) return null;
      return op === '-' ? -val : val;
    }
    return this.parsePostfix();
  }

  private parsePostfix(): number | null {
    let val = this.parsePrimary();
    if (val === null) return null;

    // 后缀百分号（15% => 0.15），但若后面紧跟运算数则留给 parseMulDiv 作为取模运算符
    while (this.peek().type === 'percent') {
      const nextTok = this.tokens[this.pos + 1];
      const looksLikeModulo =
        nextTok &&
        (nextTok.type === 'number' ||
          nextTok.type === 'ident' ||
          nextTok.type === 'lparen');
      if (looksLikeModulo) break;
      this.consume();
      val = val / 100;
    }
    return val;
  }

  private parsePrimary(): number | null {
    const tok = this.peek();

    if (tok.type === 'number' && tok.numValue !== undefined) {
      this.consume();
      return tok.numValue;
    }

    if (tok.type === 'ident') {
      this.consume();
      const name = tok.value;
      if (name in KNOWN_CONSTANTS && this.peek().type !== 'lparen') {
        return KNOWN_CONSTANTS[name];
      }
      if (!KNOWN_FUNCTIONS.has(name) || this.peek().type !== 'lparen') {
        return null;
      }
      this.consume(); // '('
      const args: number[] = [];
      if (this.peek().type !== 'rparen') {
        while (true) {
          const arg = this.parseAddSub();
          if (arg === null) return null;
          args.push(arg);
          if (this.peek().type === 'comma') {
            this.consume();
            continue;
          }
          break;
        }
      }
      if (this.peek().type !== 'rparen') return null;
      this.consume(); // ')'
      return this.applyFunction(name, args);
    }

    if (tok.type === 'lparen') {
      this.consume();
      const inner = this.parseAddSub();
      if (inner === null || this.peek().type !== 'rparen') return null;
      this.consume();
      return inner;
    }

    return null;
  }

  private applyFunction(name: string, args: number[]): number | null {
    if (args.length === 0) return null;
    let out: number | null;
    switch (name) {
      case 'sqrt': out = args.length === 1 && args[0] >= 0 ? Math.sqrt(args[0]) : null; break;
      case 'cbrt': out = args.length === 1 ? Math.cbrt(args[0]) : null; break;
      case 'abs': out = args.length === 1 ? Math.abs(args[0]) : null; break;
      case 'sign': out = args.length === 1 ? Math.sign(args[0]) : null; break;
      case 'round': out = args.length === 1 ? Math.round(args[0]) : null; break;
      case 'floor': out = args.length === 1 ? Math.floor(args[0]) : null; break;
      case 'ceil': out = args.length === 1 ? Math.ceil(args[0]) : null; break;
      case 'trunc': out = args.length === 1 ? Math.trunc(args[0]) : null; break;
      case 'sin': out = args.length === 1 ? Math.sin(args[0]) : null; break;
      case 'cos': out = args.length === 1 ? Math.cos(args[0]) : null; break;
      case 'tan': out = args.length === 1 ? Math.tan(args[0]) : null; break;
      case 'asin': out = args.length === 1 && args[0] >= -1 && args[0] <= 1 ? Math.asin(args[0]) : null; break;
      case 'acos': out = args.length === 1 && args[0] >= -1 && args[0] <= 1 ? Math.acos(args[0]) : null; break;
      case 'atan': out = args.length === 1 ? Math.atan(args[0]) : null; break;
      case 'atan2': out = args.length === 2 ? Math.atan2(args[0], args[1]) : null; break;
      case 'sinh': out = args.length === 1 ? Math.sinh(args[0]) : null; break;
      case 'cosh': out = args.length === 1 ? Math.cosh(args[0]) : null; break;
      case 'tanh': out = args.length === 1 ? Math.tanh(args[0]) : null; break;
      case 'exp': out = args.length === 1 ? Math.exp(args[0]) : null; break;
      case 'log': out = args.length === 1 && args[0] > 0 ? Math.log10(args[0]) : null; break;
      case 'log2': out = args.length === 1 && args[0] > 0 ? Math.log2(args[0]) : null; break;
      case 'log10': out = args.length === 1 && args[0] > 0 ? Math.log10(args[0]) : null; break;
      case 'ln': out = args.length === 1 && args[0] > 0 ? Math.log(args[0]) : null; break;
      case 'pow': out = args.length === 2 ? Math.pow(args[0], args[1]) : null; break;
      case 'min': out = Math.min(...args); break;
      case 'max': out = Math.max(...args); break;
      default: out = null; break;
    }
    return out !== null && Number.isFinite(out) ? out : null;
  }
}

function evaluatePureArithmetic(expr: string): { value: number; hasOperatorOrFunc: boolean; hasRadixLiteral: boolean } | null {
  const tokRes = tokenizeArithmetic(expr);
  if (!tokRes) return null;
  const parser = new ArithmeticParser(tokRes.tokens);
  const val = parser.parseAll();
  if (val === null || !Number.isFinite(val)) return null;
  return {
    value: val,
    hasOperatorOrFunc: tokRes.hasOperatorOrFunc,
    hasRadixLiteral: tokRes.hasRadixLiteral,
  };
}

// ── 离线单位换算表（0 网络依赖） ──────────────────────────────────────────────

interface LinearUnitSpec {
  group: 'storage' | 'length' | 'mass' | 'time';
  factorToBase: number;
  label: string;
}

const LINEAR_UNITS: Record<string, LinearUnitSpec> = {
  // 存储（按桌面软件直觉 1024 进制）
  b: { group: 'storage', factorToBase: 1, label: 'B' },
  byte: { group: 'storage', factorToBase: 1, label: 'B' },
  bytes: { group: 'storage', factorToBase: 1, label: 'B' },
  kb: { group: 'storage', factorToBase: 1024, label: 'KB' },
  kib: { group: 'storage', factorToBase: 1024, label: 'KiB' },
  mb: { group: 'storage', factorToBase: 1024 ** 2, label: 'MB' },
  mib: { group: 'storage', factorToBase: 1024 ** 2, label: 'MiB' },
  gb: { group: 'storage', factorToBase: 1024 ** 3, label: 'GB' },
  gib: { group: 'storage', factorToBase: 1024 ** 3, label: 'GiB' },
  tb: { group: 'storage', factorToBase: 1024 ** 4, label: 'TB' },
  tib: { group: 'storage', factorToBase: 1024 ** 4, label: 'TiB' },

  // 长度（基准: m）
  mm: { group: 'length', factorToBase: 0.001, label: 'mm' },
  cm: { group: 'length', factorToBase: 0.01, label: 'cm' },
  m: { group: 'length', factorToBase: 1, label: 'm' },
  km: { group: 'length', factorToBase: 1000, label: 'km' },
  in: { group: 'length', factorToBase: 0.0254, label: 'in' },
  inch: { group: 'length', factorToBase: 0.0254, label: 'in' },
  ft: { group: 'length', factorToBase: 0.3048, label: 'ft' },
  yd: { group: 'length', factorToBase: 0.9144, label: 'yd' },
  mi: { group: 'length', factorToBase: 1609.344, label: 'mi' },
  mile: { group: 'length', factorToBase: 1609.344, label: 'mi' },

  // 重量（基准: g）
  mg: { group: 'mass', factorToBase: 0.001, label: 'mg' },
  g: { group: 'mass', factorToBase: 1, label: 'g' },
  kg: { group: 'mass', factorToBase: 1000, label: 'kg' },
  t: { group: 'mass', factorToBase: 1_000_000, label: 't' },
  oz: { group: 'mass', factorToBase: 28.349523125, label: 'oz' },
  lb: { group: 'mass', factorToBase: 453.59237, label: 'lb' },

  // 时间（基准: s）
  ms: { group: 'time', factorToBase: 0.001, label: 'ms' },
  s: { group: 'time', factorToBase: 1, label: 's' },
  sec: { group: 'time', factorToBase: 1, label: 's' },
  min: { group: 'time', factorToBase: 60, label: 'min' },
  h: { group: 'time', factorToBase: 3600, label: 'h' },
  hr: { group: 'time', factorToBase: 3600, label: 'h' },
  d: { group: 'time', factorToBase: 86400, label: 'd' },
  day: { group: 'time', factorToBase: 86400, label: 'd' },
};

const TEMP_LABELS: Record<string, string> = {
  c: '°C',
  celsius: '°C',
  f: '°F',
  fahrenheit: '°F',
  k: 'K',
  kelvin: 'K',
};

function convertTemperature(value: number, fromUnit: string, toUnit: string): number | null {
  const f = fromUnit[0];
  const t = toUnit[0];
  let celsius: number;
  if (f === 'c') celsius = value;
  else if (f === 'f') celsius = (value - 32) * (5 / 9);
  else if (f === 'k') celsius = value - 273.15;
  else return null;

  if (t === 'c') return celsius;
  if (t === 'f') return celsius * (9 / 5) + 32;
  if (t === 'k') return celsius + 273.15;
  return null;
}

function tryEvaluateRadixConversion(expr: string, explicitEquals: boolean): CalculatorResult | null {
  const m = expr.match(/^(.+?)\s+(?:to|in|as)\s+(hex|dec|bin|oct)$/i);
  if (!m) return null;
  const lhs = evaluatePureArithmetic(m[1].trim());
  if (!lhs || !Number.isInteger(lhs.value) || lhs.value < 0 || lhs.value > 0xFFFFFFFF) return null;
  const target = m[2].toLowerCase();
  const uintVal = lhs.value >>> 0;
  let resultStr = String(uintVal);
  if (target === 'hex') resultStr = `0x${uintVal.toString(16).toUpperCase()}`;
  else if (target === 'bin') resultStr = `0b${uintVal.toString(2)}`;
  else if (target === 'oct') resultStr = `0o${uintVal.toString(8)}`;

  return {
    expression: expr,
    displayValue: resultStr,
    copyValue: resultStr,
    equationText: `${expr} = ${resultStr}`,
    explicitEquals,
    kind: 'radix',
    bases: formatBaseRepresentations(uintVal),
  };
}

function tryEvaluateUnitConversion(expr: string, explicitEquals: boolean): CalculatorResult | null {
  const m = expr.match(/^([+-]?(?:\d+(?:\.\d+)?|\.\d+))\s*([a-zA-Z]+)\s+(?:to|in)\s+([a-zA-Z]+)$/i);
  if (!m) return null;
  const rawNum = Number(m[1]);
  if (!Number.isFinite(rawNum)) return null;
  const fromKey = m[2].toLowerCase();
  const toKey = m[3].toLowerCase();
  if (fromKey === toKey) return null;

  // 温度换算
  if (fromKey in TEMP_LABELS && toKey in TEMP_LABELS) {
    const outVal = convertTemperature(rawNum, fromKey, toKey);
    if (outVal === null) return null;
    const fmt = formatNumberStrings(outVal);
    if (!fmt) return null;
    const label = TEMP_LABELS[toKey];
    const displayValue = `${fmt.display} ${label}`;
    return {
      expression: `${m[1]} ${TEMP_LABELS[fromKey]} -> ${label}`,
      displayValue,
      copyValue: fmt.copy,
      equationText: `${m[1]} ${TEMP_LABELS[fromKey]} = ${displayValue}`,
      explicitEquals,
      kind: 'unit',
    };
  }

  // 线性物理量/存储换算
  const fromUnit = LINEAR_UNITS[fromKey];
  const toUnit = LINEAR_UNITS[toKey];
  if (!fromUnit || !toUnit || fromUnit.group !== toUnit.group) return null;
  const outVal = (rawNum * fromUnit.factorToBase) / toUnit.factorToBase;
  const fmt = formatNumberStrings(outVal);
  if (!fmt) return null;
  const displayValue = `${fmt.display} ${toUnit.label}`;
  return {
    expression: `${m[1]} ${fromUnit.label} -> ${toUnit.label}`,
    displayValue,
    copyValue: fmt.copy,
    equationText: `${m[1]} ${fromUnit.label} = ${displayValue}`,
    explicitEquals,
    kind: 'unit',
  };
}

function tryEvaluatePercentOf(expr: string, explicitEquals: boolean): CalculatorResult | null {
  const m = expr.match(/^([+-]?(?:\d+(?:\.\d+)?|\.\d+))\s*%\s+of\s+(.+)$/i);
  if (!m) return null;
  const pct = Number(m[1]);
  const rhs = evaluatePureArithmetic(m[2].trim());
  if (!Number.isFinite(pct) || !rhs) return null;
  const val = (pct / 100) * rhs.value;
  const fmt = formatNumberStrings(val);
  if (!fmt) return null;
  return {
    expression: `${m[1]}% of ${m[2].trim()}`,
    displayValue: fmt.display,
    copyValue: fmt.copy,
    equationText: `${m[1]}% of ${m[2].trim()} = ${fmt.copy}`,
    explicitEquals,
    kind: 'arithmetic',
  };
}

function formatPrettyExpression(expr: string): string {
  return expr
    .replace(/\s+/g, ' ')
    .replace(/\*/g, ' \u00D7 ')
    .replace(/\//g, ' \u00F7 ')
    .replace(/\s{2,}/g, ' ')
    .trim();
}

/**
 * 评估搜索输入框是否构成严格合法的离线计算表达式。
 * 返回 null 表示该查询属于常规文件/全文搜索，绝不触发计算预览卡。
 */
export function evaluateSearchCalculator(
  rawQuery: string,
  options: EvaluateCalculatorOptions = {},
): CalculatorResult | null {
  const normalized = normalizeExpressionInput(rawQuery);
  if (!normalized || normalized.length > 160) return null;

  const explicitEquals = normalized.startsWith('=');
  if (options.requireExplicitEquals && !explicitEquals) {
    return null;
  }

  const expr = explicitEquals ? normalized.slice(1).trim() : normalized;
  if (!expr) return null;

  // 严格避让搜索算子、文件路径与反斜杠
  if (SEARCH_SCOPE_PREFIX_RE.test(expr) || expr.includes('\\')) {
    return null;
  }

  // 非显式 "=" 开头时：严格屏蔽日期、时间、IP、版本号与孤立纯数字，绝不误伤文件搜索
  if (!explicitEquals) {
    if (
      DATE_LITERAL_RE.test(expr) ||
      TIME_LITERAL_RE.test(expr) ||
      IP_OR_VERSION_RE.test(expr) ||
      PLAIN_NUMBER_RE.test(expr)
    ) {
      return null;
    }
  }

  // 1. 程序员进制显式转换 (如 "255 to hex", "0xff to bin")
  const radixRes = tryEvaluateRadixConversion(expr, explicitEquals);
  if (radixRes) return radixRes;

  // 2. 离线常用单位换算 (如 "1024mb to gb", "37c to f")
  const unitRes = tryEvaluateUnitConversion(expr, explicitEquals);
  if (unitRes) return unitRes;

  // 3. 自然百分比短语 (如 "15% of 300")
  const pctOfRes = tryEvaluatePercentOf(expr, explicitEquals);
  if (pctOfRes) return pctOfRes;

  // 4. 严格递归下降纯算术 / 科学函数 / 进制字面量求值
  const arith = evaluatePureArithmetic(expr);
  if (!arith) return null;
  if (!explicitEquals && !arith.hasOperatorOrFunc && !arith.hasRadixLiteral) {
    return null;
  }

  const fmt = formatNumberStrings(arith.value);
  if (!fmt) return null;

  const bases = arith.hasRadixLiteral ? formatBaseRepresentations(arith.value) : undefined;
  return {
    expression: formatPrettyExpression(expr),
    displayValue: fmt.display,
    copyValue: fmt.copy,
    equationText: `${expr} = ${fmt.copy}`,
    explicitEquals,
    kind: arith.hasRadixLiteral ? 'radix' : 'arithmetic',
    ...(bases ? { bases } : {}),
  };
}
