// 文档口径探针：面向用户的文档里只有一个叙述者——产品作者本人。
//
// 拦的是「把读者当需求方」「把外部指令当起因」「把工具链名词写进文档」三类，
// 不拦合理的第一人称自述（"我一开始改错了，判据当场判红"是记录，不是汇报）。
//
// 用法：
//   node scripts/check_voice.cjs            # 扫 README.md + docs/**/*.md
//   node scripts/check_voice.cjs --self-test  # 正例/反例各跑一遍，证明规则真的会红
const fs = require('fs');
const path = require('path');

const RULES = [
  { name: '需求方口吻', re: /需要你(拍板|点|定|确认|来)/, hint: '未定的写「未定」，要人上手的写「要人点一次」' },
  { name: '需求方口吻', re: /等你(定|拍板|点头|表态)/, hint: '未定的写「未定」' },
  { name: '需求方口吻', re: /待你(拍板|表态|定)/, hint: '未定的写「未定」' },
  { name: '需求方口吻', re: /你手上/, hint: '要人手点的写「要人手点一次」' },
  { name: '需求方口吻', re: /沿用你定的/, hint: '写「沿用既定的」' },
  { name: '外部指令口吻', re: /来源是一句|有人要求|收到一句|被要求做/, hint: '起因写成作者自己的判断' },
  { name: '服务口吻', re: /我这边|已为您|为您完成|替你(做|改|点)/, hint: '文档不写"替你做完了"这类服务口吻' },
  { name: '工具链名词', re: /(?<![A-Za-z])AI(?![A-Za-z])/, hint: '文档不出现 AI 字样' },
  { name: '工具链名词', re: /智能体|子代理|computer_use_tool|CU 后端/, hint: '不写代理/后端服务名' },
  { name: '工具链名词', re: /(?<![A-Za-z])Agent(?![A-Za-z])/, hint: '不写 Agent 字样' },
];

// 判据文档本身要举反例，是唯一豁免：它引用的就是这些被拦的句子。
// 除这一份之外不留任何注释级豁免——否则规则会被一句 <!-- ignore --> 绕过。
const EXEMPT = ['docs/writing-voice.md'];

function isExempt(rel) {
  return EXEMPT.some((e) => rel.split(path.sep).join('/') === e);
}

function scanText(text) {
  const hits = [];
  const lines = text.split(/\r?\n/);
  lines.forEach((line, i) => {
    for (const rule of RULES) {
      if (rule.re.test(line)) {
        hits.push({ line: i + 1, rule: rule.name, hint: rule.hint, text: line.trim().slice(0, 120) });
      }
    }
  });
  return hits;
}

function walk(dir, out) {
  for (const name of fs.readdirSync(dir)) {
    const p = path.join(dir, name);
    const st = fs.statSync(p);
    if (st.isDirectory()) walk(p, out);
    else if (name.endsWith('.md')) out.push(p);
  }
  return out;
}

const SELF_TEST = [
  { text: '这条还等你定。', want: true },
  { text: '## 仍未做（需要你拍板）', want: true },
  { text: '需要你点一次 UAC 才能验完整链路', want: true },
  { text: '来源是一句「优化界面」。', want: true },
  { text: '界面像素截图这台机器仍做不了（CU 后端长期超时）。', want: true },
  { text: '我一开始把 truncate 去掉了，判据当场判红，撤回。', want: false },
  { text: '备一批 30 天没动过的文件等你确认。', want: false },
  { text: '这条未定，默认取向见下。', want: false },
  { text: 'R2 底槽手写，三条都判 FAIL。', want: false },
  { text: '$WinREAgent、Config.Msi 整枝跳过。', want: false },
];

if (process.argv.includes('--self-test')) {
  let bad = 0;
  for (const c of SELF_TEST) {
    const hit = scanText(c.text).length > 0;
    const ok = hit === c.want;
    if (!ok) bad++;
    console.log(`${ok ? '命中/未命中 符合预期' : '反例失败'}  want=${c.want} got=${hit}  <- ${c.text}`);
  }
  console.log(bad === 0 ? `口径裸规则自检通过（${SELF_TEST.length} 条）` : `口径裸规则自检失败 ${bad} 条`);
  process.exit(bad === 0 ? 0 : 1);
}

const root = process.argv[2] || '.';
const files = [];
const skipped = [];
const readme = path.join(root, 'README.md');
if (fs.existsSync(readme)) files.push(readme);
const docsDir = path.join(root, 'docs');
if (fs.existsSync(docsDir)) walk(docsDir, files);

const targets = files.filter((f) => {
  if (isExempt(path.relative(root, f))) { skipped.push(path.relative(root, f)); return false; }
  return true;
});

let total = 0;
for (const f of targets) {
  const hits = scanText(fs.readFileSync(f, 'utf8'));
  if (hits.length === 0) continue;
  total += hits.length;
  for (const h of hits) {
    console.log(`红 ${path.relative(root, f)}:${h.line}  [${h.rule}] ${h.text}`);
    console.log(`   → ${h.hint}`);
  }
}

if (total === 0) {
  console.log(`口径绿：扫描 ${targets.length} 个面向用户的文档，规则 ${RULES.length} 条，命中 0（豁免 ${skipped.length}：判据正反例）`);
  process.exit(0);
}
console.log(`口径红：${total} 处角色错位（扫描 ${targets.length} 个文档）`);
process.exit(1);
