// 探针：把「来源 / 状态 / 动作」三个闭集在两侧语言包里逐个念一遍。
//
// 为什么要这一步：`tools.clSource_rule` 这种键漏掉时，i18next 会**原样吐出键名**，
// 界面上就出现 `tools.clSource_rule`——而它看起来像个占位符，谁也不会当成缺陷查。
// 这里直接加载真实语言包 + 真实的 `src/lib/entryWord.ts`，逐值断言「念出来的是一句人话」。
const esbuild = require('esbuild');
const path = require('path');
const fs = require('fs');
const os = require('os');

const repo = process.argv[2];
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'dockio-probe-'));

async function bundle(entry, name) {
  const out = path.join(tmp, name);
  await esbuild.build({
    entryPoints: [path.join(repo, entry)],
    bundle: true,
    platform: 'node',
    format: 'cjs',
    outfile: out,
    logLevel: 'silent',
  });
  return require(out);
}

(async () => {
  const i18nMod = await bundle('src/i18n/index.ts', 'i18n.cjs');
  const i18n = i18nMod.default;
  const words = await bundle('src/lib/entryWord.ts', 'entryWord.cjs');

  const problems = [];
  const seen = [];

  async function check(lang) {
    await i18n.changeLanguage(lang);
    const t = i18n.t.bind(i18n);

    for (const key of words.SOURCE_KEYS) {
      const text = words.sourceText(key, t);
      seen.push(`${lang} source.${key} = ${text}`);
      if (!text || text.startsWith('tools.') || text === key) {
        problems.push(`${lang}: 来源 ${key} 没有词（念出了 ${JSON.stringify(text)}）`);
      }
    }
    for (const key of words.STATE_KEYS) {
      const text = words.stateText(key, t);
      seen.push(`${lang} state.${key} = ${text}`);
      if (!text || text.startsWith('tools.')) {
        problems.push(`${lang}: 状态 ${key} 没有词（念出了 ${JSON.stringify(text)}）`);
      }
    }
    // 认不出的来源必须落到「不明」，不能顶替成任何一个具体来源。
    const fallback = words.sourceText('scheduled', t);
    const manual = words.sourceText('manual', t);
    if (fallback === manual) problems.push(`${lang}: 未知来源被念成了「手动」`);

    // 动作键：已知键要有人话，带路径的目录键要带出路径，不认识的键原样返回。
    const act = words.actionText('temp_files', t);
    seen.push(`${lang} action.temp_files = ${act}`);
    if (act.startsWith('tools.')) problems.push(`${lang}: 动作 temp_files 没有词`);
    const folder = words.actionText('folder:D:\\Apps', t);
    seen.push(`${lang} action.folder = ${folder}`);
    if (!folder.includes('D:\\Apps')) problems.push(`${lang}: 目录动作没带出路径`);
    if (words.actionText('no_such_action', t) !== 'no_such_action') {
      problems.push(`${lang}: 不认识的动作用于不该被改写`);
    }
  }

  await check('zh-CN');
  await check('en-US');

  // 两侧念出来的词不能一样——防「复制粘贴了 zh 的值」。
  // 这里原先还有一份写死的豁免 `new Set(['source.unknown', 'state.unknown'])`，
  // 但 zh 是「来源不明 / 状态不明」、en 是 "Unknown"，两侧本来就不同，那两条从来没触发过：
  // 它在唯一的防呆闸上开了两个静默口子，却没有任何一条现在需要它。批 CE 删掉。
  const zh = new Map(seen.filter((l) => l.startsWith('zh-CN ')).map((l) => {
    const [k, v] = l.slice(6).split(' = ');
    return [k, v];
  }));
  const en = new Map(seen.filter((l) => l.startsWith('en-US ')).map((l) => {
    const [k, v] = l.slice(6).split(' = ');
    return [k, v];
  }));
  for (const [k, v] of zh) {
    if (en.get(k) === v) {
      problems.push(`两侧同词：${k} = ${v}`);
    }
  }

  console.log(seen.join('\n'));
  if (problems.length) {
    console.error('\n探针失败：\n' + problems.map((p) => ' - ' + p).join('\n'));
    process.exit(1);
  }
  console.log(`\n探针绿：来源 ${words.SOURCE_KEYS.length} 档 + 状态 ${words.STATE_KEYS.length} 档 + 动作，两侧语言包都有词。`);
})().catch((err) => {
  console.error(err);
  process.exit(1);
});
