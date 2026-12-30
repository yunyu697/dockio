// 探针：扫前端的 `invoke` 调用实参，拦住 snake_case 的参数字面量。
//
// 为什么要这一步：Tauri 命令的 Rust 形参是 snake_case（`min_bytes: u64`），
// 但 `invoke(cmd, args)` 的 JS 侧键必须是 camelCase（Tauri 自己把 Rust 形参转成 camelCase 再查表）。
// 传成 `{ min_bytes }` 不会编译报错，只会在真机点下去的瞬间回一句 invalid args —— 看着有、一点就废。
// 两个工具（大文件扫描、重复文件）先后栽在这上面，所以做成静态探针常驻 gate。
//
// 用法：
//   node scripts/probe_invoke_args.cjs .              # 扫仓库，有 snake_case 键即红
//   node scripts/probe_invoke_args.cjs --self-test    # 用自带样例验证探针能红也能绿
const fs = require('fs');
const path = require('path');

function loadTs(repo) {
  // typescript 是 devDependency，从仓库里解析
  const candidates = [repo, path.resolve(__dirname, '..'), process.cwd()];
  for (const base of candidates) {
    try {
      return require(require.resolve('typescript', { paths: [base] }));
    } catch (_) { /* 继续试下一个 */ }
  }
  throw new Error('找不到 typescript，请先 npm install');
}

function walk(dir, out) {
  for (const ent of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, ent.name);
    if (ent.isDirectory()) walk(p, out);
    else if (/\.(ts|tsx)$/.test(ent.name) && !ent.name.endsWith('.d.ts')) out.push(p);
  }
}

// 解析单个源码文本，返回 { problems, calls, skipped }
function scanSource(ts, fileName, text) {
  const sf = ts.createSourceFile(fileName, text, ts.ScriptTarget.Latest, true, /\.tsx$/.test(fileName) ? ts.ScriptKind.TSX : ts.ScriptKind.TS);
  const problems = [];
  const skipped = [];
  let calls = 0;

  function keyText(name) {
    if (ts.isIdentifier(name) || ts.isStringLiteral(name) || ts.isNoSubstitutionTemplateLiteral(name)) return name.text;
    return name.getText(sf);
  }

  function visit(node) {
    if (ts.isCallExpression(node) && ts.isIdentifier(node.expression) && node.expression.text === 'invoke') {
      calls++;
      const cmdArg = node.arguments[0];
      const cmd = cmdArg && (ts.isStringLiteral(cmdArg) || ts.isNoSubstitutionTemplateLiteral(cmdArg)) ? cmdArg.text : null;
      const argsArg = node.arguments[1];
      if (argsArg) {
        if (ts.isObjectLiteralExpression(argsArg)) {
          for (const prop of argsArg.properties) {
            if (ts.isPropertyAssignment(prop) || ts.isShorthandPropertyAssignment(prop) || ts.isMethodDeclaration(prop)) {
              const key = keyText(prop.name);
              if (key.includes('_')) {
                const { line } = sf.getLineAndCharacterOfPosition(prop.getStart(sf));
                problems.push(`${fileName}:${line + 1} invoke("${cmd ?? '?'}") 的实参键 "${key}" 是 snake_case，应为 camelCase`);
              }
            }
          }
        } else if (ts.isIdentifier(argsArg) || ts.isPropertyAccessExpression(argsArg) || ts.isCallExpression(argsArg)) {
          // 实参不是字面量对象（变量/调用结果）——静态看不到键，登记为跳过，不冒充已覆盖
          const { line } = sf.getLineAndCharacterOfPosition(argsArg.getStart(sf));
          skipped.push(`${fileName}:${line + 1} invoke("${cmd ?? '?'}") 第 2 参非字面量：${argsArg.getText(sf).slice(0, 40)}`);
        }
      }
    }
    ts.forEachChild(node, visit);
  }
  visit(sf);
  return { problems, calls, skipped };
}

const arg = process.argv[2] || '.';

if (arg === '--self-test') {
  const repo = path.resolve(__dirname, '..');
  const ts = loadTs(repo);
  const bad = `import { invoke } from '@tauri-apps/api/core';\ninvoke<X>("find_duplicates", { threshold_bytes: 1, ok_key: 2 });\ninvoke("plain");\n`;
  const good = `import { invoke } from '@tauri-apps/api/core';\ninvoke<X>("find_duplicates", { thresholdBytes: 1 });\ninvoke("x", { roots, minBytes: 3 });\n`;
  const rb = scanSource(ts, 'bad.ts', bad);
  const rg = scanSource(ts, 'good.ts', good);
  if (rb.problems.length !== 2) {
    console.error(`自检失败：坏样例应报 2 条，实报 ${rb.problems.length} 条`);
    process.exit(1);
  }
  if (rg.problems.length !== 0) {
    console.error(`自检失败：好样例不该报，实报 ${rg.problems.length} 条`);
    process.exit(1);
  }
  console.log(`探针自检通过：坏样例报 ${rb.problems.length} 条，好样例 0 条。`);
  process.exit(0);
}

const repo = path.resolve(arg);
const ts = loadTs(repo);
const files = [];
walk(path.join(repo, 'src'), files);

let calls = 0;
const problems = [];
const skipped = [];
for (const f of files) {
  const r = scanSource(ts, path.relative(repo, f).replace(/\\/g, '/'), fs.readFileSync(f, 'utf8'));
  calls += r.calls;
  problems.push(...r.problems);
  skipped.push(...r.skipped);
}

console.log(`扫描 ${files.length} 个文件，invoke 调用 ${calls} 处，实参对象字面量里 snake_case 键 ${problems.length} 处，非字面量实参 ${skipped.length} 处。`);
if (skipped.length) console.log(skipped.map((s) => ' · ' + s).join('\n'));
if (problems.length) {
  console.error('\n探针失败：\n' + problems.map((p) => ' - ' + p).join('\n'));
  process.exit(1);
}
console.log('探针绿：invoke 实参键没有 snake_case。');
