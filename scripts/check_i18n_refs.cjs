const fs = require("fs");
const cp = require("child_process");
const files = cp
  .execSync("git ls-files src", { encoding: "utf8" })
  .trim()
  .split("\n")
  .filter((f) => /\.(tsx|ts)$/.test(f));
const zh = fs.readFileSync("src/i18n/locales/zh-CN.ts", "utf8");
const en = fs.readFileSync("src/i18n/locales/en-US.ts", "utf8");
function has(text, key) {
  const parts = key.split(".");
  const head = parts[0];
  const m = text.match(new RegExp("\\b" + head + ":\\s*\\{", "m"));
  if (!m) return false;
  let i = text.indexOf("{", m.index);
  let depth = 0;
  for (;; i++) {
    if (text[i] === "{") depth++;
    else if (text[i] === "}") {
      depth--;
      if (!depth) break;
    }
  }
  const block = text.slice(m.index, i);
  return parts.slice(1).every((p) => block.includes(p + ":"));
}
const used = new Set();
for (const f of files) {
  const t = fs.readFileSync(f, "utf8");
  for (const m of t.matchAll(/\bt\("(tools\.[A-Za-z0-9_.]+)"/g)) used.add(m[1]);
}
const bad = [...used].filter((k) => !has(zh, k) || !has(en, k));
console.log(bad.length ? "缺键: " + bad.join(",") : "tools 引用键 " + used.size + " 个两侧齐全");
