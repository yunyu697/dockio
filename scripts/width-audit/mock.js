// Dockio 多宽度布局取证用的最小 Tauri 替身 + 几何探针。
// 由 scripts\width-audit.ps1 注入到 dist 副本的 index.html 之前。
// 只喂「系统清理」页要读的命令，其它命令一律 reject（页面显示错误条，布局照常渲染）。
// ?geom=1 时把几何结果写进 document.body[data-geom]，供 --dump-dom 读；
// ?arm=1 时自动点一次主按钮，摊出两段式确认按钮的 armed 态（这一态最容易挤坏）。
(function () {
  var now = Math.floor(Date.now() / 1000);
  var GB = 1024 * 1024 * 1024;
  var binSize = Math.round(23.7 * GB);
  var thumbSize = Math.round(7 * 1024 * 1024);
  var tempSize = Math.round(21.7 * GB);
  var data = {
    query_recycle_bin: { size_bytes: binSize, item_count: 104761, drives: [], skipped: [], measured_at: now },
    query_thumbnail_cache: { file_count: 30, size_bytes: thumbSize, entries: [] },
    query_temp_files: { size_bytes: tempSize, file_count: 246439, entries: [], measured_at: now },
    scan_temp_files: { size_bytes: tempSize, file_count: 246439, entries: [], measured_at: now },
    get_settings: {},
    query_system_metrics: null,
    is_elevated: true,
  };

  window.__TAURI_INTERNALS__ = {
    metadata: { currentWebview: { windowLabel: "main", label: "main" } },
    transformCallback: function (cb) {
      var id = Math.floor(Math.random() * 1e9);
      window["_" + id] = cb;
      return id;
    },
    invoke: function (cmd) {
      if (Object.prototype.hasOwnProperty.call(data, cmd)) return Promise.resolve(data[cmd]);
      return Promise.reject(new Error("mock: no data for " + cmd));
    },
  };

  var params = new URLSearchParams(location.search);
  var wantArm = params.get("arm") === "1";
  var wantGeom = params.get("geom") === "1";
  // ?long=1：把叶子文本替换成「长名称 + 长路径」型超长串，专查横向溢出与硬切。
  // 真实数据里这几类最长：规则名（用户自己起）、文件路径、域名、程序名。
  var wantLong = params.get("long") === "1";

  function pickAccent() {
    var btns = Array.prototype.slice.call(document.querySelectorAll("button"));
    return (
      btns.filter(function (b) {
        return /btn-accent/.test(b.className) && /确认清理|确认清空/.test(b.textContent || "");
      })[0] || btns.filter(function (b) { return /btn-accent/.test(b.className); }).pop()
    );
  }

  if (wantArm) {
    var tries = 0;
    var tick = setInterval(function () {
      tries += 1;
      var hit = pickAccent();
      if (hit) {
        hit.click();
        clearInterval(tick);
      } else if (tries > 40) {
        clearInterval(tick);
      }
    }, 100);
  }

  if (wantLong) {
    // 只污染「像名字的」文本：读数（23.7 GB · 104761 项、已索引 986415 项）一律跳过。
    // 否则量到的全是「把读数字段拉长」这种真机上不存在的越界，白红一片还指错对象。
    function nameish(s) {
      if (!/[\u4e00-\u9fa5]{2,}|[A-Za-z]{6,}/.test(s)) return false; // 至少两个汉字或六个字母
      if (/\d{3,}/.test(s)) return false; // 带大数字的是读数，不是名字
      if (/[·|]/.test(s)) return false; // 多段拼起来的读数行
      return true;
    }
    // 注入发生在 geom 之前留 1s 渲染时间；只污染叶子文本，不动结构
    setTimeout(function () {
      var leaves = document.querySelectorAll("span, p, h1, h2, h3, div, td, dd");
      Array.prototype.forEach.call(leaves, function (el) {
        if (el.children.length) return;
        var t = (el.textContent || "").trim();
        if (!t || t.length < 2 || !nameish(t)) return;
        el.textContent = t + " · " + t + "（长名称）· C:\\ProgramData\\VeryLongCompanyName\\nested\\" + t;
      });
    }, 1500);
  }

  if (wantGeom) {
    setTimeout(function () {
      var vw = document.documentElement.clientWidth;
      var parts = [];
      parts.push("W=" + vw);
      parts.push("scrollW=" + document.documentElement.scrollWidth);

      var aside = document.querySelector("aside.side");
      if (aside) {
        var ar = aside.getBoundingClientRect();
        parts.push("SIDEBAR=" + Math.round(ar.width) + "/" + aside.getAttribute("data-sidebar"));
      }

      var clipped = [];
      var outOfCard = [];
      var offView = [];
      var hardClip = [];
      var all = Array.prototype.slice.call(document.querySelectorAll("button, a, span, h1, h2, h3, p"));
      all.forEach(function (el) {
        var cs = getComputedStyle(el);
        if (cs.display === "none" || cs.visibility === "hidden") return;
        var r = el.getBoundingClientRect();
        if (r.width < 1 || r.height < 1) return;
        var label = (el.textContent || "").trim().slice(0, 16);
        // 固定高度装不下自己的内容 —— 中文被压成竖排、第二行被切掉的直接证据。
        if (el.scrollHeight > el.clientHeight + 1 && cs.display !== "inline") {
          if (el.children.length === 0 || el.tagName === "BUTTON") {
            clipped.push(el.tagName.toLowerCase() + '"' + label + '"' + el.clientHeight + "<" + el.scrollHeight);
          }
        }
        // 文本溢出却没有截断提示（既没 ellipsis 也没 line-clamp）＝ 硬切：
        // 读的人看不到全文，也没有 title 兜底，长路径/长规则名最先在这里露出来。
        // 只看叶子文本：容器（整卡 button、flex 行）的 scrollWidth 会被子元素溢出带起来，
        // 那量到的是「孩子越界」而不是「这段话被切」，会指错对象。
        if (el.children.length === 0 && cs.display !== "inline" && el.clientWidth > 0 && el.scrollWidth > el.clientWidth + 1) {
          var clamp = cs.webkitLineClamp || "none";
          if (cs.textOverflow !== "ellipsis" && (clamp === "none" || clamp === "")) {
            hardClip.push(el.tagName.toLowerCase() + '"' + label + '"' + el.clientWidth + "<" + el.scrollWidth);
          }
        }
        var card = el.closest(".card");
        if (card && label) {
          var cr = card.getBoundingClientRect();
          if (r.right > cr.right + 1 && r.width > 2) {
            outOfCard.push(el.tagName.toLowerCase() + '"' + label + '"+' + Math.round(r.right - cr.right));
          }
        }
        if (label && r.right > vw + 1 && r.width > 2) {
          offView.push(el.tagName.toLowerCase() + '"' + label + '"+' + Math.round(r.right - vw));
        }
      });

      parts.push("CLIPPED=" + (clipped.slice(0, 6).join(" ") || "none"));
      parts.push("HARDCLIP=" + (hardClip.slice(0, 6).join(" ") || "none"));
      parts.push("OUTCARD=" + (outOfCard.slice(0, 6).join(" ") || "none"));
      parts.push("OFFVIEW=" + (offView.slice(0, 6).join(" ") || "none"));
      document.body.setAttribute("data-geom", parts.join("|"));
    }, 2600);
  }
})();
