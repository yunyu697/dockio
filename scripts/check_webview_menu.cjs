#!/usr/bin/env node
// 跨项目硬约束：WebView 项目默认关掉 WebView2 自带的右键菜单。
// Dockio 没有自绘右键菜单，因此原生设置关闭并读回，页面侧捕获兜底。
const fs = require("node:fs");
const path = require("node:path");

function checkTexts({ helper, main, entry }) {
  const errors = [];
  if (!helper.includes("SetAreDefaultContextMenusEnabled(false)")) {
    errors.push("platform/webview.rs 缺 SetAreDefaultContextMenusEnabled(false)");
  }
  if (!helper.includes("AreDefaultContextMenusEnabled(&mut enabled)")) {
    errors.push("platform/webview.rs 缺 AreDefaultContextMenusEnabled 读回");
  }
  if (!helper.includes("enabled.as_bool()")) {
    errors.push("platform/webview.rs 缺读回判定");
  }
  if (!main.includes("app.webview_windows()")) {
    errors.push("main.rs 未遍历 app.webview_windows()");
  }
  if (!main.includes("disable_default_context_menus(&window)")) {
    errors.push("main.rs setup 未对 webview 窗口调用 disable_default_context_menus");
  }
  if (!/addEventListener\(\s*["']contextmenu["']/.test(entry)) {
    errors.push("src/main.tsx 缺 contextmenu 兜底监听");
  }
  if (!entry.includes("preventDefault()")) {
    errors.push("src/main.tsx contextmenu 未 preventDefault");
  }
  return errors;
}

function selfTest() {
  const good = {
    helper: "SetAreDefaultContextMenusEnabled(false) AreDefaultContextMenusEnabled(&mut enabled) enabled.as_bool()",
    main: "for (label, window) in app.webview_windows() { disable_default_context_menus(&window) }",
    entry: 'document.addEventListener("contextmenu", (event) => { event.preventDefault(); }, { capture: true });',
  };
  if (checkTexts(good).length !== 0) {
    console.error("self-test: 好样例应通过");
    return 1;
  }
  const badCases = [
    ["缺原生关闭", { ...good, helper: "AreDefaultContextMenusEnabled(&mut enabled) enabled.as_bool()" }],
    ["缺读回", { ...good, helper: "SetAreDefaultContextMenusEnabled(false)" }],
    ["未遍历窗口", { ...good, main: "disable_default_context_menus(&window)" }],
    ["缺页面兜底", { ...good, entry: "console.log('no listener')" }],
  ];
  for (const [name, sample] of badCases) {
    if (checkTexts(sample).length === 0) {
      console.error(`self-test: 坏样例未报红：${name}`);
      return 1;
    }
  }
  console.log(`webkit-right-menu self-test: ${badCases.length} 个坏样例均报红，好样例通过`);
  return 0;
}

if (process.argv.includes("--self-test")) {
  process.exit(selfTest());
}

const root = process.argv[2] || ".";
const read = (rel) => {
  const file = path.join(root, rel);
  return fs.existsSync(file) ? fs.readFileSync(file, "utf8") : "";
};
const errors = checkTexts({
  helper: read("src-tauri/src/platform/webview.rs"),
  main: read("src-tauri/src/main.rs"),
  entry: read("src/main.tsx"),
});
if (errors.length > 0) {
  for (const err of errors) console.error(`webview 右键门禁：${err}`);
  process.exit(1);
}
console.log("webview 右键门禁：原生关闭+读回、窗口遍历、页面捕获兜底齐全");
