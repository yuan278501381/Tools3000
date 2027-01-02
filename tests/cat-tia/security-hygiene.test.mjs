/**
 * security-hygiene.test.mjs — 第 17 重安全与密码学静态左移门禁 (check-security-hygiene.mjs) 防回退测试集
 *
 * 覆盖正反例不变量：
 *   1. Rule-S1: 精准拦截 PEM 私钥头、AWS/阿里云/GitHub/Google/OpenAI 连续高危凭据字面量；
 *      允许分段拼接写法与多语言词典目录豁免；
 *   2. Rule-S2: 精准拦截直接传入或经单跳 let 变量传入密码学/签名敏感形参及密钥字段的硬编码字面量
 *      （包含多行参数、concat! 宏、字节串/字节数组）；允许 synthetic_test_material(...) 与明文空口令；
 *   3. Rule-S3: 校验 .github/secret_scanning.yml 契约与禁止提交 .pem/.key/.p12/.pfx 私钥文件；
 *   4. 真实仓库运行 check-security-hygiene.mjs 必须 0 违规通过，且受 CAT-TIA 精确纳管。
 */

import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  auditRuleS3SecurityConfigAndKeyFiles,
  classifyHardcodedCryptoLiteral,
  runSecurityHygieneAudit,
  scanFileRuleS1Secrets,
  scanRustFileRuleS2CryptoLiterals,
} from '../../scripts/gates/check-security-hygiene.mjs';
import { discoverAllUnits } from '../../scripts/cat-tia/discovery.mjs';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const REPO_ROOT = path.resolve(__dirname, '..', '..');

function makeTempDir(prefix) {
  return fs.mkdtempSync(path.join(os.tmpdir(), `t3k_sec_hygiene_${prefix}_`));
}

test('1. Rule-S1: 精准拦截各类连续高危凭据字面量，放行分段拼接与词典目录', () => {
  const fakePem = ['-----BEG', 'IN PRIVATE KEY-----\nMIIE'].join('');
  const fakeAws = ['AKIA', 'IOSFODNN7EXAMPLE'].join('');
  const fakeAli = ['LTAI', '5tAbCdEfGh123456'].join('');
  const fakeGh = ['ghp_', '1234567890abcdefghij'].join('');
  const fakeGoogle = ['AIza', 'SySecret1234567'].join('');
  const fakeOpenAi = ['sk-', 'proj-abcdefghijklmnop'].join('');

  const badRust = [
    `let a = "${fakePem}";`,
    `let b = "${fakeAws}";`,
    `let c = "${fakeAli}";`,
    `let d = "${fakeGh}";`,
    `let e = "${fakeGoogle}";`,
    `let f = "${fakeOpenAi}";`,
  ].join('\n');

  const hits = scanFileRuleS1Secrets('crates/t3k-demo/src/lib.rs', badRust);
  const ids = new Set(hits.map((h) => h.patternId));
  assert.ok(ids.has('private_key_pem'));
  assert.ok(ids.has('aws_access_key_id'));
  assert.ok(ids.has('aliyun_access_key_id'));
  assert.ok(ids.has('github_token'));
  assert.ok(ids.has('google_api_key'));
  assert.ok(ids.has('openai_or_stripe_key'));

  // 分段拼接（脱敏单测推荐写法）必须 0 误报
  const safeRust = [
    'let a = concat!("sk-", "proj-1234567890abcdef");',
    'let b = concat!("AIza", "SySecret12345");',
    'let c = concat!("-----BEGIN ", "PRIVATE KEY-----");',
    'let d = concat!("ghp_", "1234567890abcdefghij");',
  ].join('\n');
  assert.deepEqual(scanFileRuleS1Secrets('crates/t3k-demo/src/tests.rs', safeRust), []);

  // 多语言词典目录遵循 .github/secret_scanning.yml 边界，不触发误报
  assert.deepEqual(scanFileRuleS1Secrets('i18n/locales/de.json', badRust), []);
  assert.deepEqual(scanFileRuleS1Secrets('resources/locales/native/de.json', badRust), []);
});

test('2. Rule-S2: 精准拦截密码学/签名原语与密钥字段硬编码字面量（含单跳 let 与 concat!），放行合成材料构造器', () => {
  const badCryptoRust = `
    fn demo() {
      // 1. 直接字面量盐值与密钥（复现 CodeQL #43/#44/#45）
      let _ = compute_baidu_sign("app1", "apple", "1435660288", "12345678");
      let _ = compute_youdao_sign("app1", "hello", "salt1", "1700000000", "sec1");
      let _ = build_ali_translate_request("hi", "en", "zh", &prof, "nonce-1", 1, 2);
      // 2. concat! 宏仍会被 CodeQL 展开为字面量，必须同样拦截
      let _ = hmac_sha256_bytes(concat!("my-", "key").as_bytes(), b"msg");
      // 3. 单跳本地 let 绑定传播
      let pass = "Correct-Pass-2026!";
      let _ = encrypt_envelope("{}", pass);
      // 4. 结构体字段与属性赋值硬编码密钥
      let _p = S3SigV4Params {
        secret_access_key: "hardcoded-sk".to_string(),
      };
      obj.secret_access_key = "another-hardcoded-sk".to_string();
      // 5. WebDAV / S3 传输层直传字面量
      let _dav = WebDavBackupTransport::new("https://a".into(), "u".into(), "pass".into(), mock);
      let _s3 = S3BackupTransport::new("https://r2".into(), "auto".into(), "b".into(), "p".into(), "ak".into(), "SK_TEST".into(), true, mock);
    }
  `;
  const hits = scanRustFileRuleS2CryptoLiterals('crates/t3k-demo/src/tests.rs', badCryptoRust);
  const roles = hits.map((h) => `${h.symbol}:${h.role}`);
  assert.ok(roles.includes('compute_baidu_sign:salt'));
  assert.ok(roles.includes('compute_baidu_sign:secret'));
  assert.ok(roles.includes('compute_youdao_sign:salt'));
  assert.ok(roles.includes('compute_youdao_sign:secret'));
  assert.ok(roles.includes('build_ali_translate_request:nonce'));
  assert.ok(roles.includes('hmac_sha256_bytes:key'));
  assert.ok(roles.includes('encrypt_envelope:passphrase'));
  assert.ok(roles.includes('secret_access_key:field'));
  assert.ok(roles.includes('secret_access_key:assign'));
  assert.ok(roles.includes('WebDavBackupTransport::new:password'));
  assert.ok(roles.includes('S3BackupTransport::new:secret_access_key'));

  // 合法写法（合成构造器、运行期变量、空口令明文包、函数定义与注释）必须 0 误报
  const safeCryptoRust = `
    // 注释中的示例 compute_baidu_sign("app", "q", "1435660288", "12345678") 不应误报
    pub fn compute_baidu_sign(appid: &str, q: &str, salt: &str, secret: &str) -> String {
      String::new()
    }
    struct S3SigV4Params {
      pub secret_access_key: String,
    }
    fn safe_test() {
      let salt = synthetic_test_material("ENV_SALT", 0x5A, &[0x29, 0x3B]);
      let secret = synthetic_test_material("ENV_SEC", 0x5A, &[0x10, 0x3F]);
      let _ = compute_baidu_sign("app1", "apple", &salt, &secret);
      let _ = verify_and_extract_package(&wire, "");
      let _ = serialize_backup_wire_bytes(&env, false, "");
      let _p = S3SigV4Params { secret_access_key: secret };
    }
  `;
  assert.deepEqual(
    scanRustFileRuleS2CryptoLiterals('crates/t3k-demo/src/tests.rs', safeCryptoRust),
    []
  );

  // 字节数组字面量分类器自检
  assert.ok(classifyHardcodedCryptoLiteral('[0x01, 0x02, 0x03]'));
  assert.ok(classifyHardcodedCryptoLiteral('[0u8; 32]'));
  assert.equal(classifyHardcodedCryptoLiteral('""', { allowEmpty: true }), null);
});

test('3. Rule-S3: 校验 .github/secret_scanning.yml 契约并拦截未授权私钥文件', () => {
  const tmp = makeTempDir('s3');
  try {
    // 缺失 .github/secret_scanning.yml 且包含 .pem 私钥文件 -> 双双拦截
    fs.mkdirSync(path.join(tmp, 'scripts'), { recursive: true });
    fs.writeFileSync(path.join(tmp, 'scripts', 'leaked.pem'), 'dummy', 'utf8');
    const badRes = auditRuleS3SecurityConfigAndKeyFiles(tmp);
    assert.ok(badRes.some((v) => v.file === '.github/secret_scanning.yml'));
    assert.ok(badRes.some((v) => v.file === 'scripts/leaked.pem'));

    // 补齐合规配置并移除私钥文件 -> 通过
    fs.rmSync(path.join(tmp, 'scripts', 'leaked.pem'));
    fs.mkdirSync(path.join(tmp, '.github'), { recursive: true });
    fs.writeFileSync(
      path.join(tmp, '.github', 'secret_scanning.yml'),
      'paths-ignore:\n  - "i18n/locales/**"\n  - "resources/locales/native/**"\n',
      'utf8'
    );
    assert.deepEqual(auditRuleS3SecurityConfigAndKeyFiles(tmp), []);

    // 未锁死 40 位 SHA 的第三方 GitHub Action 必须被 Rule-S3 拦截；锁死 40 位 SHA 与本地 Composite Action 合法放行
    fs.mkdirSync(path.join(tmp, '.github', 'workflows'), { recursive: true });
    fs.writeFileSync(
      path.join(tmp, '.github', 'workflows', 'sample.yml'),
      [
        'jobs:',
        '  test:',
        '    steps:',
        '      - uses: actions/checkout@v4',
        '      - uses: ./.github/actions/setup-node-and-gates',
        '      - uses: actions/setup-node@49933ea5288caeca8642d1e84afbd3f7d6820020 # v4',
      ].join('\n'),
      'utf8'
    );
    const unpinnedRes = auditRuleS3SecurityConfigAndKeyFiles(tmp);
    assert.equal(unpinnedRes.length, 1);
    assert.ok(unpinnedRes[0].message.includes('actions/checkout@v4'));
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});

test('4. 真实仓库运行第 17 重安全与密码学左移门禁必须 0 违规通过且受 CAT-TIA 纳管', () => {
  const realAudit = runSecurityHygieneAudit(REPO_ROOT);
  assert.equal(
    realAudit.passed,
    true,
    `真实仓库安全与密码学门禁应 0 违规通过，违规=${realAudit.violations.map((v) => v.message).join('\n')}`
  );
  assert.ok(realAudit.scannedRustFiles >= 800, '应覆盖全仓 800+ Rust 源文件');

  const units = discoverAllUnits(REPO_ROOT, { scopes: ['gates'] });
  assert.ok(
    units.some((u) => u.id === 'gate:security-hygiene'),
    'CAT-TIA 必须自动发现 gate:security-hygiene 静态门禁单元'
  );
  assert.ok(
    units.some((u) => u.testFileAbs && u.testFileAbs.endsWith('security-hygiene.test.mjs')),
    'CAT-TIA 必须自动纳管 tests/cat-tia/security-hygiene.test.mjs'
  );
});
