import { describe, expect, it } from 'vitest';
import { evaluateSearchCalculator } from './calculatorEngine';

describe('evaluateSearchCalculator', () => {
  it('evaluates basic arithmetic, precedence, parentheses, implicit multiplication, and full-width symbols', () => {
    expect(evaluateSearchCalculator('23*5+5')?.copyValue).toBe('120');
    expect(evaluateSearchCalculator('23×5＋5')?.copyValue).toBe('120');
    expect(evaluateSearchCalculator('(12 + 8) / 4')?.copyValue).toBe('5');
    expect(evaluateSearchCalculator('2(3+4)')?.copyValue).toBe('14');
    expect(evaluateSearchCalculator('2^3^2')?.copyValue).toBe('512');
    expect(evaluateSearchCalculator('10 % 3')?.copyValue).toBe('1');
    // 消除浮点尾差
    expect(evaluateSearchCalculator('0.1 + 0.2')?.copyValue).toBe('0.3');
  });

  it('supports intuitive percentages and scientific functions', () => {
    expect(evaluateSearchCalculator('200 + 15%')?.copyValue).toBe('230');
    expect(evaluateSearchCalculator('200 - 15%')?.copyValue).toBe('170');
    expect(evaluateSearchCalculator('198 * 85%')?.copyValue).toBe('168.3');
    expect(evaluateSearchCalculator('15% of 300')?.copyValue).toBe('45');
    expect(evaluateSearchCalculator('sqrt(144) + pow(2, 3)')?.copyValue).toBe('20');
    expect(evaluateSearchCalculator('log(1000)')?.copyValue).toBe('3');
    // Issue #121 扩展科学计算函数（指数/对数/反三角/双曲/立方根/常数 tau）
    expect(evaluateSearchCalculator('exp(0)')?.copyValue).toBe('1');
    expect(Number(evaluateSearchCalculator('exp(1)')?.copyValue)).toBeCloseTo(Math.E, 8);
    expect(evaluateSearchCalculator('log2(8)')?.copyValue).toBe('3');
    expect(evaluateSearchCalculator('log10(1000)')?.copyValue).toBe('3');
    expect(evaluateSearchCalculator('sin(pi / 2)')?.copyValue).toBe('1');
    expect(Number(evaluateSearchCalculator('asin(1)')?.copyValue)).toBeCloseTo(Math.PI / 2, 8);
    expect(Number(evaluateSearchCalculator('acos(0)')?.copyValue)).toBeCloseTo(Math.PI / 2, 8);
    expect(Number(evaluateSearchCalculator('atan2(1, 1)')?.copyValue)).toBeCloseTo(Math.PI / 4, 8);
    expect(evaluateSearchCalculator('cbrt(27)')?.copyValue).toBe('3');
    expect(evaluateSearchCalculator('sinh(0) + cosh(0) + tanh(0)')?.copyValue).toBe('1');
    expect(evaluateSearchCalculator('trunc(-3.9)')?.copyValue).toBe('-3');
    expect(evaluateSearchCalculator('sign(-42)')?.copyValue).toBe('-1');
    expect(evaluateSearchCalculator('tau / pi')?.copyValue).toBe('2');
    // 越界定义域与溢出安全返回 null
    expect(evaluateSearchCalculator('asin(2)')).toBeNull();
    expect(evaluateSearchCalculator('log2(0)')).toBeNull();
    expect(evaluateSearchCalculator('exp(1000)')).toBeNull();
  });

  it('supports programmer radix literals and explicit base conversions', () => {
    const hexLit = evaluateSearchCalculator('0xff');
    expect(hexLit?.copyValue).toBe('255');
    expect(hexLit?.bases).toEqual({ dec: '255', hex: '0xFF', bin: '0b11111111' });

    const toHex = evaluateSearchCalculator('255 to hex');
    expect(toHex?.copyValue).toBe('0xFF');
    expect(toHex?.kind).toBe('radix');

    const exprBin = evaluateSearchCalculator('0x100 + 64');
    expect(exprBin?.copyValue).toBe('320');
    expect(exprBin?.bases?.hex).toBe('0x140');
  });

  it('supports offline storage, length, mass, and temperature unit conversions', () => {
    expect(evaluateSearchCalculator('1024mb to gb')?.displayValue).toBe('1 GB');
    expect(evaluateSearchCalculator('37c to f')?.displayValue).toBe('98.6 °F');
    expect(evaluateSearchCalculator('100cm to m')?.displayValue).toBe('1 m');
    expect(evaluateSearchCalculator('2.5kg to g')?.copyValue).toBe('2500');
  });

  it('strictly rejects wildcards, filenames, dates, IPs, versions, scope operators, and plain numbers', () => {
    const nonCalcInputs = [
      '*.pdf',
      'test*1',
      '2*3.txt',
      '*report*',
      '2026-12-03',
      '2026/12/03',
      '192.168.1.1',
      'v1.6.12',
      '2026',
      'ext:*.md',
      'path:C:\\Users\\2026-01',
      'content:23*5+5',
      'env',
      '10/0',
      'log2',
      'log2file',
      'v2',
      'exp2026.txt',
    ];
    for (const q of nonCalcInputs) {
      expect(evaluateSearchCalculator(q), `should not evaluate "${q}"`).toBeNull();
    }
  });

  it('honors explicit "=" prefix even in content search mode or for dates/numbers', () => {
    expect(evaluateSearchCalculator('23*5+5', { requireExplicitEquals: true })).toBeNull();
    expect(evaluateSearchCalculator('=23*5+5', { requireExplicitEquals: true })?.copyValue).toBe('120');
    expect(evaluateSearchCalculator('=2026-12-03')?.copyValue).toBe('2011');
  });
});
