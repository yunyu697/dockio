// 发行说明探针：docs/release-notes/*.md 是给用户看的，不是内部复盘。
//
// 这份文件会被三处原样读走：GitHub Release 正文、更新通道清单的 notes 字段
// （客户端「设置 → 检查更新」直接渲染它）、以及留档。所以它只许写「用户会看到什么」，
// 不许出现函数名、内部枚举、单测名、门禁读数、台账编号、机器名、盘符读数表。
//
// 用法：
//   node scripts/check_release_notes.cjs .            # 扫 docs/release-notes/*.md
//   node scripts/check_release_notes.cjs --self-test  # 正反例各跑一遍，证明规则真的会红
const fs = require('fs');
const path = require('path');

const MAX_BODY_CHARS = 1800;
const MAX_ITEM_CHARS = 140;
const MIN_ITEMS = 2;
const MAX_ITEMS = 8;

const RULES = [
  { name: '代码片段', re: /`[^`\n]+`/, hint: '发行说明不写代码/函数名，改写成用户看到的现象' },
  { name: '函数名', re: /\b(?:[A-Z][a-z]{2,})(?:[A-Z][a-z0-9]+)+\b/, hint: '删掉 API 名，只说「清空回收站」这类动作' },
  { name: '全大写 API 名', re: /\b[A-Z]{2,}[a-z]*[A-Z][A-Za-z]{2,}\b/, hint: '删掉 API 名' },
  { name: '十六进制错误码', re: /0x[0-9a-fA-F]{4,}/, hint: '用户看不到错误码，说「系统回报的意外结果」即可' },
  { name: '内部枚举', re: /(?<![A-Za-z])(residue|cleared|skipped|partial)(?![A-Za-z])/i, hint: '把状态改成中文结果句' },
  { name: '测试与门禁', re: /cargo test|npm run|cargo build|\bgate\b|单测|断言|门禁/, hint: '测试读数进提交与台账，不进发行说明' },
  { name: '台账编号', re: /\b(?:CI|DT|WT|GW|DP)\d+\b/, hint: '删编号，未做的功能写成「下一版」' },
  { name: '机器名', re: /\b7B18\b|\b7B54\b|THINKBOOK|MS-7B/, hint: '删机器名，读者不关心在谁的机器上量的' },
  { name: '路径变量', re: /%TEMP%|%APPDATA%|%LOCALAPPDATA%|\\\\Users\\\\/, hint: '删路径，改写成「临时文件」「设置目录」' },
  { name: '第三方软件名', re: /火绒|HipsTray|Defender|360安全卫士|clash|Clash/, hint: '删第三方软件名，判据写成「安全软件」' },
  { name: '工程内部词', re: /互斥锁|原子计数|线程池|进程级|缓存 TTL|选择器|探针文件/, hint: '这些是实现细节，发行说明只写结果' },
  { name: '表格', re: /^\s*\|/, hint: '发行说明不摆读数表，一句汇总即可' },
];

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

// 结构判据：标题必须是 "# Dockio <版本>"，正文有 2–8 条短列表项，整体不超长。
function scanShape(text) {
  const hits = [];
  const lines = text.split(/\r?\n/).filter((l) => l.trim().length > 0);
  if (lines.length === 0) return [{ line: 0, rule: '空文件', hint: '发行说明不能为空', text: '' }];
  if (!/^#\s+Dockio\s+\d+\.\d+\.\d+(?:-[A-Za-z0-9]+)?\s*$/.test(lines[0].trim())) {
    hits.push({ line: 1, rule: '标题格式', hint: '首行写「# Dockio 5.6.1」', text: lines[0].slice(0, 120) });
  }
  const items = lines.filter((l) => /^\s*[-*]\s+/.test(l));
  if (items.length < MIN_ITEMS) {
    hits.push({ line: 0, rule: '条目太少', hint: `至少 ${MIN_ITEMS} 条用户可见变化`, text: `现有 ${items.length} 条` });
  }
  if (items.length > MAX_ITEMS) {
    hits.push({ line: 0, rule: '条目太多', hint: `最多 ${MAX_ITEMS} 条，其余合并或删`, text: `现有 ${items.length} 条` });
  }
  for (const it of items) {
    const body = it.replace(/^\s*[-*]\s+/, '');
    if (body.length > MAX_ITEM_CHARS) {
      hits.push({ line: 0, rule: '单条过长', hint: `单条压到 ${MAX_ITEM_CHARS} 字以内`, text: body.slice(0, 120) });
    }
  }
  const body = lines.slice(1).join('\n');
  if (body.length > MAX_BODY_CHARS) {
    hits.push({ line: 0, rule: '整体过长', hint: `正文压到 ${MAX_BODY_CHARS} 字以内（现 ${body.length} 字）`, text: '' });
  }
  return hits;
}

const SELF_TEST = [
  { text: '# Dockio 9.9.9\n\n这一版修好了清空回收站。\n\n- 多个盘一起清不再互相卡住。\n- 已经空了的回收站再点一次不再报错。', want: false },
  { text: '旧实现给每个卷各开一条线程，同时调 `SHEmptyRecycleBinW`。\n- 示例条目。', want: true },
  { text: '系统回 `0x8000ffff`（E_UNEXPECTED）。\n- 示例条目。', want: true },
  { text: '`cargo test` 574 passed，`npm run gate` 全绿。\n- 示例条目。', want: true },
  { text: '排在 CI3。\n- 示例条目。', want: true },
  { text: '真机（7B18，装机版）四卷清空。\n- 示例条目。', want: true },
  { text: '| 卷 | 清前 | 结果 |\n| --- | --- | --- |', want: true },
  { text: '清后判 residue，并说出还剩几项。\n- 示例条目。', want: true },
  { text: '火绒全程在跑，没有拦截。\n- 示例条目。', want: true },
  { text: '这一版改了两处。', want: true },
];

if (process.argv.includes('--self-test')) {
  let bad = 0;
  for (const c of SELF_TEST) {
    const hit = scanText(c.text).length + scanShape(c.text).length > 0;
    const ok = hit === c.want;
    if (!ok) bad++;
    console.log(`${ok ? '符合预期' : '反例失败'}  want=${c.want} got=${hit}  <- ${c.text.split('\n')[0]}`);
  }
  console.log(bad === 0 ? `发行说明裸规则自检通过（${SELF_TEST.length} 条）` : `发行说明裸规则自检失败 ${bad} 条`);
  process.exit(bad === 0 ? 0 : 1);
}

const root = process.argv[2] || '.';
const all = process.argv.includes('--all');
const dir = path.join(root, 'docs', 'release-notes');
if (!fs.existsSync(dir)) {
  console.log('发行说明探针：没有 docs/release-notes 目录，跳过');
  process.exit(0);
}

// 默认只校验「当前版本」那一份：它会被发版链原样写进通道清单，是唯一会被用户读到的。
// 历史版本已发布、也不再进任何通道清单，用 --all 只做体检，不参与门禁——
// 否则几十份老文件全红，闸门永远红着，等于没有闸门。
let files;
if (all) {
  files = fs.readdirSync(dir).filter((n) => n.endsWith('.md')).map((n) => path.join(dir, n));
  if (files.length === 0) {
    console.log('发行说明探针：目录里没有 .md，跳过');
    process.exit(0);
  }
} else {
  const conf = JSON.parse(fs.readFileSync(path.join(root, 'src-tauri', 'tauri.conf.json'), 'utf8'));
  const one = path.join(dir, `${conf.version}.md`);
  if (!fs.existsSync(one)) {
    console.log(`红 docs/release-notes/${conf.version}.md 不存在：发版前必须给当前版本写一份发行说明`);
    process.exit(1);
  }
  files = [one];
}

let total = 0;
for (const f of files) {
  const text = fs.readFileSync(f, 'utf8');
  const hits = scanText(text).concat(scanShape(text));
  if (hits.length === 0) continue;
  total += hits.length;
  for (const h of hits) {
    console.log(`红 ${path.relative(root, f)}:${h.line}  [${h.rule}] ${h.text}`);
    console.log(`   → ${h.hint}`);
  }
}

if (total === 0) {
  console.log(`发行说明绿：扫描 ${files.length} 份，规则 ${RULES.length} 条 + 结构 5 条，命中 0`);
  process.exit(0);
}
console.log(`发行说明红：${total} 处不该出现在用户面前的内容（扫描 ${files.length} 份）`);
process.exit(1);
