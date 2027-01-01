// Dockio 多宽度布局取证用的最小 Tauri 替身 + 几何探针。
// 由 scripts\width-audit.ps1 注入到 dist 副本的 index.html 之前。
// 只喂取证要读的命令，其它命令一律 reject（页面显示错误条，布局照常渲染）。
// ?geom=1 时把几何结果写进 document.body[data-geom]，供 --dump-dom 读；
// ?arm=1 时自动点一次主按钮，摊出两段式确认按钮的 armed 态（这一态最容易挤坏）；
// ?view=<tool view> 时自动点开某个工具详情视图（工具网格没有 URL 深链，只能点）；
// ?long=1 时用「长名称 / 长路径 / 长域名」型真实字段值喂数据，专查横向溢出与硬切。
(function () {
  var now = Math.floor(Date.now() / 1000);
  var GB = 1024 * 1024 * 1024;
  var binSize = Math.round(23.7 * GB);
  var thumbSize = Math.round(7 * 1024 * 1024);
  var tempSize = Math.round(21.7 * GB);

  // 参数必须在造数据之前解析：long 模式的数据本身就是「超长字段」。
  var params = new URLSearchParams(location.search);
  var wantArm = params.get("arm") === "1";
  var wantGeom = params.get("geom") === "1";
  var wantLong = params.get("long") === "1";
  var wantView = (params.get("view") || "").trim();
var wantTab = (params.get("tab") || "").trim();
  // ?cleanup=1 时把「一键清理进行中」这一态摊出来（运行态与进度条只能点出来，没有深链）。
  var wantCleanup = params.get("cleanup") === "1";
  // ?traffic=nodriver|file|file-picked|waiting|waiting-file|running|running-paused|file-done
  // 流量监控准备态/等待态/完成态的造态开关（view=traffic 时生效）。
  var wantTraffic = (params.get("traffic") || "").trim();
  var wantTrafficTab = (params.get("trafficTab") || "").trim();
  var wantConnEmpty = params.get("connEmpty") === "1";
  var wantConnMenu = params.get("connMenu") === "1";
  // ?cpu=idle|fail —— 仪表盘 CPU 卡两态取证：idle 0.4（应显示 <1%），fail -1（应显示 —）。
  var wantCpu = (params.get("cpu") || "").trim();
  // ?quick=empty —— 仪表盘常用工具条空态（刚安装、还没用过任何工具、也没自定义）。
  var wantQuickEmpty = params.get("quick") === "empty";
  // ?quickLong=1 —— 只把超长名称注入仪表盘常用工具条内部，专查胶囊与段标签截断。
  var wantQuickLong = params.get("quickLong") === "1";
  // ?theme=light|dark —— 指定设置里的主题（默认沿用原有缺省主题）。
  var wantTheme = (params.get("theme") || "").trim();
  var mockToolRecent = wantQuickEmpty
    ? []
    : ["largeFiles", "traffic", "processes"];
  var mockQuickTools = wantQuickEmpty
    ? []
    : ["systemJunk", "network", "startup"];

  // 真实数据里这几类最长：用户起的计划名、目录路径、文件名、域名、进程名。
  var LONG_NAME = wantLong
    ? "每周日深夜对系统盘做一次彻底清理（含回收站、旧系统目录与休眠文件，保留最近七天）"
    : "周日晚间清理";
  var LONG_DIR = wantLong
    ? "C:\\Users\\Tyler Zhang\\AppData\\Local\\Packages\\Microsoft.Windows.Search_cw5n1h2txyewy\\LocalState\\VeryLongNestedFolderName\\deeper-level-cache\\archive"
    : "D:\\Downloads";
  var LONG_FILE = wantLong
    ? "Quarterly-Business-Review-Archive-2019-2024-consolidated-master-copy-final-approved-v12.iso"
    : "build-cache.iso";
  var LONG_HOST = wantLong
    ? "very-long-service-endpoint-name.tenant-with-long-name.internal.corporate.example.net"
    : "localhost";

  // ?thermal=ok|acpi|none —— 温度与风扇卡的三态：
  //   ok   提权拿到的整套（每核 / 主板 / 风扇 / 显卡 / 硬盘）
  //   acpi 只有免提权那一条 ACPI 热区（界面要给提权出口）
  //   none 这台机器什么都没报（界面要给原因，不给 0）
  var wantThermal = (params.get("thermal") || "ok").trim();

  function thermalSnapshot(mode) {
    var at = "unix:" + now;
    if (mode === "none") {
      return { ok: false, collected_at: at, source: "acpi", reason: "no_thermal_zone", readings: [] };
    }
    var acpi = {
      hardware: "ACPI 热区",
      kind: "ThermalZone",
      type: "Temperature",
      name: "\\_TZ.TZ00",
      value: 27.9,
      unit: "°C",
    };
    if (mode === "acpi") {
      return { ok: true, collected_at: at, source: "acpi", reason: "acpi_only", readings: [acpi] };
    }
    var board = "MSI MAG Z390 TOMAHAWK (MS-7B18) / Nuvoton NCT6797D";
    var cpu = "Intel Core i9-9900K";
    var gpu = "AMD Radeon RX 5700 XT";
    var disk = "Storage";
    var rows = [
      { hardware: cpu, kind: "Cpu", type: "Temperature", name: "CPU Package", value: 62, unit: "°C" },
      { hardware: board, kind: "Motherboard", type: "Temperature", name: "CPU Core", value: 63.5, unit: "°C" },
      { hardware: board, kind: "Motherboard", type: "Temperature", name: "Temperature #1", value: 66.5, unit: "°C" },
      { hardware: board, kind: "Motherboard", type: "Temperature", name: "Temperature #2", value: 36, unit: "°C" },
      { hardware: board, kind: "Motherboard", type: "Temperature", name: "Temperature #3", value: 14, unit: "°C" },
      { hardware: board, kind: "Motherboard", type: "Temperature", name: "Temperature #5", value: 51, unit: "°C" },
      { hardware: gpu, kind: "GpuAmd", type: "Temperature", name: "GPU Core", value: 44, unit: "°C" },
      { hardware: gpu, kind: "GpuAmd", type: "Temperature", name: "GPU Hot Spot", value: 44, unit: "°C" },
      { hardware: gpu, kind: "GpuAmd", type: "Fan", name: "GPU Fan", value: 690, unit: "RPM" },
      { hardware: disk, kind: "Storage", type: "Temperature", name: "Temperature", value: 39, unit: "°C" },
      { hardware: disk, kind: "Storage", type: "Temperature", name: "Temperature", value: 46, unit: "°C" },
      { hardware: disk, kind: "Storage", type: "Temperature", name: "Temperature", value: 26, unit: "°C" },
      { hardware: disk, kind: "Storage", type: "Temperature", name: "Temperature", value: 28, unit: "°C" },
      { hardware: disk, kind: "Storage", type: "Temperature", name: "Temperature", value: 40, unit: "°C" },
    ];
    var cores = [56, 58, 61, 59, 64, 60, 57, 62];
    for (var i = 0; i < cores.length; i += 1) {
      rows.push({
        hardware: cpu,
        kind: "Cpu",
        type: "Temperature",
        name: "CPU Core #" + (i + 1),
        value: cores[i],
        unit: "°C",
      });
    }
    var rpms = [890.5, 612.2, 0, 0, 476, 670, 0];
    for (var j = 0; j < rpms.length; j += 1) {
      rows.push({
        hardware: board,
        kind: "Motherboard",
        type: "Fan",
        name: "Fan #" + (j + 1),
        value: rpms[j],
        unit: "RPM",
      });
    }
    return { ok: true, collected_at: at, source: "sidecar", reason: "", readings: rows };
  }

  var plan = {
    id: "p1",
    name: LONG_NAME,
    days: ["sun"],
    time: "23:30",
    actions: {
      temp_files: true,
      recycle_bin: true,
      thumbnail_cache: false,
      wsl_compact: false,
      system_junk: true,
    },
    enabled: true,
    last_run: null,
    last_key: 0,
    min_bytes: 2 * GB,
    notify: false,
    dry_run: true,
    targets: [{ path: LONG_DIR, older_days: 30 }],
    review_minutes: 10,
  };

  var rule = {
    id: "r-folder",
    enabled: true,
    target: "folder",
    threshold_bytes: 4 * GB,
    schedule: null,
    action: "notify_only",
    path: LONG_DIR,
    older_days: 30,
    junk_scope: null,
    junk_exclude: [],
  };

  var hit = {
    name: LONG_FILE,
    path: LONG_DIR + "\\" + LONG_FILE,
    size_bytes: Math.round(3.4 * GB),
    modified_ms: (now - 86400 * 120) * 1000,
    age_days: 120,
    group: "archive",
  };

  var largeResult = {
    roots: ["D:\\"],
    threshold_bytes: 100 * 1024 * 1024,
    older_days: 30,
    scanned_files: 986415,
    matched: 42,
    bytes: Math.round(61.3 * GB),
    denied: 7,
    stop_reason: "none",
    elapsed_ms: 92500,
    truncated: false,
    groups: [{ label: "archive", bytes: Math.round(3.4 * GB), count: 1 }],
    entries: [hit],
    tree: [
      {
        path: "D:\\",
        label: "D:\\",
        depth: 0,
        bytes: Math.round(61.3 * GB),
        files: 986415,
        direct_bytes: 0,
        direct_files: 0,
        hit_bytes: Math.round(61.3 * GB),
        hit_count: 42,
        children: [
          {
            path: LONG_DIR,
            label: LONG_DIR.split("\\").pop(),
            depth: 1,
            bytes: Math.round(3.4 * GB),
            files: 128,
            direct_bytes: Math.round(3.4 * GB),
            direct_files: 128,
            hit_bytes: Math.round(3.4 * GB),
            hit_count: 1,
            children: [],
          },
        ],
      },
    ],
  };

  var ports = [
    {
      protocol: "TCP",
      family: "IPv4",
      local_addr: LONG_HOST,
      local_port: 54321,
      remote_addr: LONG_HOST,
      remote_port: 443,
      state: "established",
      pid: 88760,
      process: wantLong
        ? "Microsoft.Photos.ServiceHost.auxiliary.signature.verification.worker.exe"
        : "dockio.exe",
      terminable: true,
      risky: false,
      risky_kind: "",
    },
    {
      protocol: "TCP",
      family: "IPv6",
      local_addr: "::",
      local_port: 135,
      remote_addr: "",
      remote_port: 0,
      state: "listen",
      pid: 1088,
      process: "svchost.exe",
      terminable: false,
      risky: false,
      risky_kind: "",
    },
    // 长档必带一条真 IPv6 双向连接：地址列在 1024 只能靠折行承载，
    // 这条样本是那个场景的固定证据（以前只有 `::`，短到测不出折行）。
    ...(wantLong
      ? [
          {
            protocol: "TCP",
            family: "IPv6",
            local_addr: "fe80::1c2d:4f8a:9b3e:7d21",
            local_port: 51234,
            remote_addr: "2606:4700:4700::1111",
            remote_port: 443,
            state: "established",
            pid: 88760,
            process: "dockio.exe",
            terminable: true,
            risky: false,
            risky_kind: "",
          },
        ]
      : []),
  ];

  var adapters = [
    {
      name: LONG_HOST,
      description: wantLong
        ? "Intel(R) Wi-Fi 6E AX211 160MHz Wireless Network Adapter with Extended Vendor Description Field"
        : "Intel(R) Wi-Fi 6E AX211 160MHz",
      guid: "{0c9a4a4e-2a3b-4a5b-9c3d-7f1e2b3c4d5e}",
      if_index: 12,
      mac: "9C:2F:9D:11:22:33",
      admin: "up",
      status: "up",
      addresses: ["192.168.100.234/24", "fe80::1234:5678:9abc:def0/64"],
      gateways: ["192.168.100.1"],
      dns: ["192.168.100.1", "223.5.5.5"],
      mtu: 1500,
    },
  ];

  var settingsMock = {
    tool_recent: mockToolRecent.slice(),
    tool_recent_seeded: true,
    quick_tools: mockQuickTools.slice(),
  };
  if (wantLong) {
    settingsMock.theme = "dark";
    settingsMock.locale = "zh-CN";
    settingsMock.rules = [rule];
    settingsMock.tool_use = {};
  }
  if (wantTheme) settingsMock.theme = wantTheme;

  var data = {
    query_recycle_bin: { size_bytes: binSize, item_count: 104761, drives: [], skipped: [], measured_at: now },
    query_thumbnail_cache: { file_count: 30, size_bytes: thumbSize, entries: [] },
    query_temp_files: { size_bytes: tempSize, file_count: 246439, entries: [], measured_at: now },
    scan_temp_files: { size_bytes: tempSize, file_count: 246439, entries: [], measured_at: now },
    get_settings: settingsMock,
    query_system_metrics: null,
    query_thermal: thermalSnapshot(wantThermal),
    is_elevated: true,

    // ---- 规则页（#/rules）----
    cleanup_plan_list: [plan],
    cleanup_plan_history: [],
    rule_watches: [],
    rule_fire_states: [
      {
        id: "r-folder",
        fires_as: "under",
        metric: Math.round(0.8 * GB),
        threshold: 4 * GB,
        why: "",
        cooling_secs: 0,
        last_fire_at: null,
        trail_since: now - 86400 * 20,
        crossings_30d: 0,
        covered_30d: true,
        say: null,
      },
    ],
    cleanup_log_rule_receipts: [],
    cleanup_log_folder_history: {
      path: LONG_DIR,
      days: 90,
      runs: 6,
      files: 1842,
      bytes: Math.round(12.4 * GB),
      last_at: now - 86400 * 3,
    },
    cleanup_log_folder_rollup: [],
    // 清理计划详情还会拉「排除清单」与「成效读数」：缺了它们整页在错误态，
    // 计划卡根本不渲染，量到的 PASS 就是「什么都没显示」的 PASS。
    cleanup_skip_list: [],
    cleanup_skip_audit: { days: 7, rules: [], rows: [] },
    cleanup_skip_narrow_state: [],
    cleanup_skip_narrow_receipts: [],
    cleanup_skip_narrow_sweep: [],
    cleanup_plan_pending: [],
    cleanup_plan_stats: {
      days: 7,
      runs: 4,
      dry_runs: 2,
      gated: 1,
      freed_bytes: Math.round(38.2 * GB),
      by_action: [],
      last_at: now - 86400 * 2,
      last_freed: Math.round(9.4 * GB),
      last_failed: 0,
      next_run: null,
      plans_enabled: 1,
    },

    // ---- 大文件视图（tools?view=largeFiles）----
    large_files_roots: [
      { path: "C:\\", label: "C:", kind: "drive" },
      { path: LONG_DIR, label: LONG_DIR, kind: "folder" },
    ],
    large_files_scan: null,
    large_files_cancel: null,
    large_files_status: {
      running: false,
      roots: ["D:\\"],
      progress: { scanned: 986415, matched: 42, bytes: Math.round(61.3 * GB), current: "", elapsed_ms: 92500 },
      finished: true,
      stop_reason: "none",
      result: largeResult,
    },

    // ---- 网络视图（tools?view=network）----
    query_port_usage: ports,
    query_network_adapters: adapters,
    query_network_shares: [],

    // ---- 仪表盘（#/dashboard）----
    // 这七项曾长期缺席：缺的 invoke 一律 reject，state 停在 null，而首屏有几处
    // 直接读字段。于是整棵树在首帧前被 React 卸载——截出来是一张纯背景，
    // 连侧栏都没有，只有 `#root` 剩 0 个子节点。补齐后首屏才可截图取证。
    query_system_metrics: {
      cpu_percent: wantCpu === "idle" ? 0.4 : wantCpu === "fail" ? -1 : 23,
      mem_total_bytes: Math.round(31.9 * GB),
      mem_available_bytes: Math.round(11.4 * GB),
      disk_total_bytes: Math.round(476.9 * GB),
      disk_free_bytes: Math.round(27.2 * GB),
      disk_root: "C:",
    },
    recycle_bin_last: { at: now - 7200, bytes: Math.round(12.4 * GB), ok: true },
    query_search_index: {
      edb_size_bytes: Math.round(2.1 * GB),
      item_count: 148203,
      items_to_index: 0,
      status: "Idle",
    },
    cleanup_log_list: [],
    // 各项「上次清理」：演示态。回收站 2 天前清过、缩略图 5 天前清过、临时文件从没清过，
    // 工具页两项（系统占用 1 天前清过、WSL 从没压缩过）——五项把
    // 「清过 / 清过 / 从未清理 / 清过 / 从未清理」摆在一屏里。
    cleanup_log_last_clears: [
      { key: "recycle_bin", at: now - 2 * 86400, bytes: Math.round(23.7 * GB), ok: true, source: "manual" },
      { key: "thumbnail_cache", at: now - 5 * 86400, bytes: 7 * 1024 * 1024, ok: true, source: "manual" },
      { key: "system_junk", at: now - 86400, bytes: Math.round(4.2 * GB), ok: true, source: "manual" },
    ],
    cleanup_log_summary: {
      days: 30,
      bytes: Math.round(38.2 * GB),
      entries: 12,
      dry: 3,
      skipped: 1,
      failed: 0,
      plan_bytes: Math.round(30.4 * GB),
      rule_bytes: Math.round(7.8 * GB),
      manual_bytes: Math.round(12.4 * GB),
      unknown_bytes: 0,
      plan_entries: 8,
      rule_entries: 4,
      manual_entries: 9,
      unknown_entries: 0,
      interrupted_runs: 1,
      topup_entries: 2,
      topup_bytes: Math.round(6.1 * GB),
    },
    cleanup_plan_receipts: [],
    disk_guard_status: {
      enabled: true,
      root: "C:",
      roots: ["C:", "D:"],
      free_gb: 30,
      plan_id: "p1",
      cooldown_min: 30,
      last_at: now - 86400,
      last_try: now - 3600,
      last_note: "",
      free_bytes: Math.round(27.2 * GB),
      total_bytes: Math.round(476.9 * GB),
      plan_exists: true,
      plan_name: LONG_NAME,
      plan_enabled: true,
      state: "short",
      next_at: now + 1800,
      report: {
        fires: 2,
        freed_bytes: Math.round(18.6 * GB),
        tightest: null,
        last: null,
        settled: true,
        empty: 1,
        empty_streak: 1,
        spell_secs: 5400,
        spell_freed: Math.round(18.6 * GB),
        tried: [],
        stuck: false,
      },
      cooldown_now: 60,
      hands: [],
      drives: [
        {
          root: "C:",
          free_bytes: Math.round(27.2 * GB),
          total_bytes: Math.round(476.9 * GB),
          state: "short",
        },
        {
          root: "D:",
          free_bytes: Math.round(412 * GB),
          total_bytes: Math.round(931.5 * GB),
          state: "ok",
        },
      ],
    },

    // ---- 计划任务 / 服务（工具页两个只读列表）----
    // 这两份数据以前 mock 里没有，页面在 mock 下只会停在 error 上；3.6.0 起体检页
    // 把慢应用指到这两个列表的具体行，没有数据就取不了「定位态」的证据。
    // 任务路径与 dwm 的 task_path、Winmgmt 与 WmiPrvSE 的 image 是配对的，别单独改。
    // 进程列表同理：以前没有这份数据，进程页在 mock 下停在 error 上，
    // 「加载中 / 有数据 / 空」三态就少了一态可取证。
    query_processes: [
      {
        pid: 4412,
        name: "chrome.exe",
        parent_pid: 1012,
        threads: 48,
        memory_bytes: Math.round(1.8 * GB),
        terminable: true,
        risky: true,
        risky_kind: "browser",
      },
      {
        pid: 8724,
        name: "Doubao.exe",
        parent_pid: 1012,
        threads: 32,
        memory_bytes: Math.round(1.1 * GB),
        terminable: true,
        risky: false,
        risky_kind: "",
      },
      {
        pid: 4,
        name: "System",
        parent_pid: 0,
        threads: 214,
        memory_bytes: Math.round(0.02 * GB),
        terminable: false,
        risky: false,
        risky_kind: "",
      },
      {
        pid: 1208,
        name: "explorer.exe",
        parent_pid: 812,
        threads: 96,
        memory_bytes: Math.round(0.24 * GB),
        terminable: true,
        risky: false,
        risky_kind: "",
      },
    ],
    query_scheduled_tasks: [
      {
        name: "DwmPerf",
        path: "\\Microsoft\\Windows\\Desktop Window Manager\\DwmPerf",
        state: "Ready",
        enabled: true,
        owner: "SYSTEM",
        needs_admin: true,
        exec_image: "dwm.exe",
      },
      {
        name: "MicrosoftEdgeUpdateTaskMachineCore",
        path: "\\Microsoft\\EdgeUpdate\\MicrosoftEdgeUpdateTaskMachineCore",
        state: "Ready",
        enabled: true,
        owner: "SYSTEM",
        needs_admin: true,
        exec_image: "microsoftedgeupdate.exe",
      },
      {
        name: "WeTypeUpdateTask",
        path: "\\WeType\\WeTypeUpdateTask",
        state: "Disabled",
        enabled: false,
        owner: "Tyler Zhang",
        needs_admin: false,
        exec_image: "wetype_update.exe",
      },
      {
        name: "OneDriveStandaloneUpdater",
        path: "\\OneDrive\\OneDriveStandaloneUpdater",
        state: "Ready",
        enabled: true,
        owner: "Tyler Zhang",
        needs_admin: false,
        exec_image: "onedrive.exe",
      },
      {
        name: "CreateExplorerShellUnelevatedTask",
        path: "\\CreateExplorerShellUnelevatedTask",
        state: "Running",
        enabled: true,
        owner: "Administrators",
        needs_admin: true,
        exec_image: "explorer.exe",
      },
    ],
    query_services: [
      {
        name: "Winmgmt",
        display_name: "Windows Management Instrumentation",
        state: "running",
        start_type: "auto",
        binary_path: "C:\\Windows\\system32\\svchost.exe -k netsvcs -p",
        critical: true,
        // 体检页 WmiPrvSE.exe 那行指向的就是它（宿主是 svchost，镜像是 WmiPrvSE）。
        image: "wmiprvse.exe",
      },
      {
        name: "Spooler",
        display_name: "Print Spooler",
        state: "running",
        start_type: "auto",
        binary_path: "C:\\Windows\\System32\\spoolsv.exe",
        critical: false,
        image: "spoolsv.exe",
      },
      {
        name: "DiagTrack",
        display_name: "Connected User Experiences and Telemetry",
        state: "stopped",
        start_type: "disabled",
        binary_path: "C:\\Windows\\System32\\svchost.exe -k utcsvc -p",
        critical: false,
        image: null,
      },
      {
        name: "LenovoVantageService",
        display_name: "Lenovo Vantage Service",
        state: "running",
        start_type: "demand",
        binary_path:
          "\"C:\\Program Files (x86)\\Lenovo\\Vantage\\Service\\Launch\\LenovoVantageLauncher.exe\" /service",
        critical: false,
        image: "lenovovantagelauncher.exe",
      },
      {
        name: "WSearch",
        display_name: "Windows Search",
        state: "pending",
        start_type: "auto",
        binary_path: "C:\\Windows\\system32\\SearchIndexer.exe /Embedding",
        critical: false,
        image: "searchindexer.exe",
      },
    ],

    // ---- 一键体检（#/health）----
    // 三档严重度各给两条，启动项给两条失效行：截图要能同时量到红/橙/蓝三种行、
    // 清单分隔线与死项两栏截断，否则「版式正常」只是「只有一种行看起来正常」。
    // 启动项：12 项，五种来源都有，含 3 条死链与 4 条已禁用；命令行形态刻意做杂
    // （带引号全路径、裸路径、cmd 套壳、rundll32、.lnk），逼出命令行解析的边界。
    query_startup_items: [
      {
        id: "hkcu_run:Doubao",
        name: "Doubao",
        command:
          "\"C:\\Users\\Tyler Zhang\\AppData\\Local\\Doubao\\Application\\app\\Doubao.exe\" --auto-launch",
        source: "hkcu_run",
        scope: "hkcu",
        deletable: true,
        disabled: true,
      },
      {
        id: "hklm_run:MicrosoftEdgeAutoLaunch",
        name: "MicrosoftEdgeAutoLaunch",
        command:
          "\"C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe\" --no-startup-window",
        source: "hklm_run",
        scope: "hklm",
        deletable: false,
        disabled: false,
      },
      {
        id: "hkcu_run:WeTypeUpdate",
        name: "WeTypeUpdate",
        command: "C:\\Program Files\\Tencent\\WeType\\3.0.4.27\\wetype_update.exe /silent",
        source: "hkcu_run",
        scope: "hkcu",
        deletable: true,
        disabled: false,
      },
      {
        id: "hkcu_run:Thunder",
        name: "Thunder",
        command: "cmd.exe /c \"D:\\Thunder\\Thunder.exe\" --boot",
        source: "hkcu_run",
        scope: "hkcu",
        deletable: true,
        disabled: true,
      },
      {
        id: "hklm_run:RtkAudUService",
        name: "RtkAudUService",
        command: "rundll32.exe \"C:\\Windows\\System32\\RtkAudUService64.dll\",Entry",
        source: "hklm_run",
        scope: "hklm",
        deletable: false,
        disabled: false,
      },
      {
        id: "hkcu_run:OneDrive",
        name: "OneDrive",
        command: "\"C:\\Program Files\\Microsoft OneDrive\\OneDrive.exe\" /background",
        source: "hkcu_run",
        scope: "hkcu",
        deletable: true,
        disabled: true,
      },
      {
        id: "hkcu_startup:Steam",
        name: "Steam",
        command: "Steam.lnk",
        source: "hkcu_startup",
        scope: "hkcu",
        deletable: true,
        disabled: false,
      },
      {
        id: "hklm_run:Adobe Updater Startup Utility",
        name: "Adobe Updater Startup Utility",
        command:
          "\"C:\\Program Files (x86)\\Common Files\\Adobe\\Updater\\UpdaterStartupUtility.exe\" -mode=silent",
        source: "hklm_run",
        scope: "hklm",
        deletable: false,
        disabled: false,
      },
      {
        id: "hklm_run:LenovoVantage",
        name: "Lenovo Vantage Service Launcher",
        command:
          "\"C:\\Program Files (x86)\\Lenovo\\Vantage\\Service\\Launch\\LenovoVantageLauncher.exe\" /boot",
        source: "hklm_run",
        scope: "hklm",
        deletable: false,
        disabled: true,
      },
      {
        id: "hkcu_run:OldTool",
        name: "OldTool",
        command: "D:\\Green\\oldtool\\run.bat",
        source: "hkcu_run",
        scope: "hkcu",
        deletable: true,
        disabled: false,
      },
      {
        id: "hklm_wow_run:LegacyHelper",
        name: "LegacyHelper",
        command: "\"C:\\Program Files (x86)\\Legacy\\helper32.exe\" -min",
        source: "hklm_wow_run",
        scope: "hklm",
        deletable: false,
        disabled: true,
      },
      {
        id: "hklm_startup:SecurityHealth",
        name: "SecurityHealth",
        command: "SecurityHealth.lnk",
        source: "hklm_startup",
        scope: "hklm",
        deletable: false,
        disabled: true,
      },
    ],

    run_health_checkup: {
      checked_at: now,
      issues: [
        {
          id: "disk_low:C:\\",
          kind: "disk_low",
          severity: "high",
          params: { root: "C:\\", free: "27.2", total: "476.9", percent: "6" },
          action: "tools-disk",
          measured_at: now - 60,
        },
        {
          id: "recycle_bin",
          kind: "recycle_bin",
          severity: "high",
          params: { size: "23.7", count: "104761" },
          action: "cleanup",
          measured_at: now - 300,
        },
        {
          id: "temp_files",
          kind: "temp_files",
          severity: "medium",
          params: { size: "21.7", count: "246439" },
          action: "cleanup",
          measured_at: now - 300,
        },
        {
          id: "startup_dead",
          kind: "startup_dead",
          severity: "medium",
          params: { count: "3" },
          action: "tools-startup",
          measured_at: now - 60,
        },
        {
          id: "startup_crowd",
          kind: "startup_crowd",
          severity: "low",
          params: { count: "12" },
          action: "tools-startup",
          measured_at: now - 60,
        },
        {
          id: "port_owner_gone",
          kind: "port_owner_gone",
          severity: "low",
          params: { count: "2" },
          action: "tools-ports",
          measured_at: now - 60,
        },
      ],
      unmeasured: [],
      startup: {
        total: 12,
        disabled: 4,
        dead: [
          {
            id: "hkcu_run:AdobeUpdater",
            name: "Adobe Updater Startup Utility",
            command:
              "\"C:\\Program Files (x86)\\Common Files\\Adobe\\Updater\\UpdaterStartupUtility.exe\" -mode=silent",
            reason: "missing_file",
          },
          {
            id: "hklm_run:LenovoVantage",
            name: "Lenovo Vantage Service Launcher",
            command:
              "\"C:\\Program Files (x86)\\Lenovo\\Vantage\\Service\\Launch\\LenovoVantageLauncher.exe\" /boot",
            reason: "missing_file",
          },
          {
            id: "hkcu_run:OldTool",
            name: "OldTool",
            command: "D:\\Green\\oldtool\\run.bat",
            reason: "missing_file",
          },
        ],
      },
      // 开机账：数值取自真机日志（ev100 / ev101），不是编的。
      boot: {
        samples: [
          {
            at: "2026-12-19T11:04:01.901Z",
            boot_ms: 86279,
            main_path_ms: 16379,
            post_boot_ms: 69900,
            startup_apps: 22,
            logon_wait_ms: 1003,
            devices_ms: 3264,
            explorer_ms: 3062,
            degraded: false,
          },
          {
            at: "2026-12-17T14:42:00.900Z",
            boot_ms: 34474,
            main_path_ms: 15974,
            post_boot_ms: 18500,
            startup_apps: 35,
            logon_wait_ms: 28718,
            devices_ms: 3273,
            explorer_ms: 3925,
            degraded: false,
          },
          // 下面两条是演示用样本（不是真机读数）：趋势条要有参照才看得出「这次慢了」，
          // 而真机只留下 12-17 / 12-19 两条。交付时会说明截图里这两根是演示数据。
          {
            at: "2026-12-15T09:20:11.000Z",
            boot_ms: 35800,
            main_path_ms: 16000,
            post_boot_ms: 19000,
            startup_apps: 35,
            logon_wait_ms: 27900,
            devices_ms: 3200,
            explorer_ms: 3900,
            degraded: false,
          },
          {
            at: "2026-12-12T08:03:47.000Z",
            boot_ms: 33200,
            main_path_ms: 15800,
            post_boot_ms: 17200,
            startup_apps: 34,
            logon_wait_ms: 27600,
            devices_ms: 3180,
            explorer_ms: 3870,
            degraded: false,
          },
        ],
        // 与后端 trend_of() 同口径：前 4 条（12-17 / 12-15 / 12-12 作历史）中位 34474，
        // 进桌面后中位 18500；两条差都过线 → slower。
        trend: {
          count: 4,
          history: 3,
          boot_median_ms: 34474,
          boot_delta_ms: 51805,
          post_median_ms: 18500,
          post_delta_ms: 51400,
          verdict: "slower",
        },
        slow_apps: [
          {
            name: "msedge.exe",
            path: "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe",
            total_ms: 63170,
            extra_ms: 58170,
            at: "2026-12-19T11:04:01.901Z",
            startup_id: "hklm_run:MicrosoftEdgeAutoLaunch",
          },
          {
            name: "Doubao.exe",
            path: "C:\\Users\\Tyler Zhang\\AppData\\Local\\Doubao\\Application\\app\\Doubao.exe",
            total_ms: 44689,
            extra_ms: 39689,
            at: "2026-12-19T11:04:01.901Z",
            startup_id: "hkcu_run:Doubao",
          },
          {
            name: "wetype_update.exe",
            path: "C:\\Program Files\\Tencent\\WeType\\3.0.4.27\\wetype_update.exe",
            total_ms: 12584,
            extra_ms: 7584,
            at: "2026-12-19T11:04:01.901Z",
            startup_id: "hkcu_run:WeTypeUpdate",
          },
          {
            name: "dwm.exe",
            path: "C:\\Windows\\System32\\dwm.exe",
            total_ms: 10639,
            extra_ms: 5639,
            at: "2026-12-19T11:04:01.901Z",
            // 桌面窗口管理器不是自启项：真机上也找不到对应的启动项，所以这里就是 null。
            startup_id: null,
            // 只给任务侧出口（任务路径是取证用的样例值，真机不一定存在同名任务）。
            task_path: "\\Microsoft\\Windows\\Desktop Window Manager\\DwmPerf",
            service_name: null,
          },
          {
            name: "WmiPrvSE.exe",
            path: "C:\\Windows\\System32\\wbem\\WmiPrvSE.exe",
            total_ms: 8971,
            extra_ms: 3971,
            at: "2026-12-19T11:04:01.901Z",
            // WMI 提供程序主机由服务拉起，「在启动项里看」跳过去只会扑空，不给出口。
            startup_id: null,
            task_path: null,
            // 服务侧唯一命中 Winmgmt（WMI 自己的宿主服务）。
            service_name: "Winmgmt",
          },
          {
            name: "svchost.exe",
            path: "C:\\Windows\\System32\\svchost.exe",
            total_ms: 7420,
            extra_ms: 2420,
            at: "2026-12-19T11:04:01.901Z",
            // 共享宿主：同一个 exe 挂了十几个服务，一条都不是唯一答案，
            // 所以既不给 task_path / service_name，也不闭嘴——列候选（R1）。
            startup_id: null,
            task_path: null,
            service_name: null,
            candidate_total: 7,
            candidates: [
              { kind: "service", id: "DiagTrack", label: "Connected User Experiences and Telemetry" },
              { kind: "service", id: "DPS", label: "Diagnostic Policy Service" },
              { kind: "service", id: "WdiServiceHost", label: "Diagnostic Service Host" },
              { kind: "service", id: "WdiSystemHost", label: "Diagnostic System Host" },
              { kind: "service", id: "SysMain", label: "SysMain" },
            ],
          },
        ],
      },
      reclaimable_bytes: Math.round(45.4 * GB),
    },
  };

  // 慢应用行的三个新字段：老样例没写，这里补默认值，免得每个字面量都要重复一遍。
  data.run_health_checkup.boot.slow_apps.forEach(function (app) {
    app.candidates = app.candidates || [];
    app.candidate_total = app.candidate_total || 0;
    if (app.deed === undefined) app.deed = null;
  });
  // 两态各摆一条：一条已认账（kept），一条还没等到新开机（pending）。
  data.run_health_checkup.boot.slow_apps.forEach(function (app) {
    if (app.name === "dwm.exe") {
      app.deed = { kind: "task", action: "disable", at: now - 172800, verdict: "kept" };
    }
    if (app.name === "msedge.exe") {
      app.deed = { kind: "startup", action: "disable", at: now - 86400, verdict: "pending" };
    }
  });
  // 结论行带「其中 2 项已处置」：与上面两条 deed 自洽，不编第三个数字。
  data.run_health_checkup.issues.push({
    id: "boot_slow",
    kind: "boot_slow",
    severity: "medium",
    params: {
      at: "2026-12-19T11:04:01.901Z",
      boot: "34.5",
      post: "18.5",
      apps: "35",
      top: "msedge.exe",
      topsec: "63.2",
      extrasec: "58.2",
      handled: "2",
    },
    action: "tools-startup",
    measured_at: now - 60,
  });

  // ?noboot=1：把开机账拿掉，换成「要管理员权限」——量未提权那一态与它的提权出口。
  if (params.get("noboot") === "1") {
    data.run_health_checkup.boot = null;
    data.run_health_checkup.unmeasured = [{ key: "boot", action: "elevate" }];
  }

  // ?boots=2：只剩两条样本 —— 历史不够，趋势条必须说「才量到 2 次」而不下判词。
  if (params.get("boots") === "2") {
    data.run_health_checkup.boot.samples = data.run_health_checkup.boot.samples.slice(0, 2);
    data.run_health_checkup.boot.trend = {
      count: 2,
      history: 1,
      boot_median_ms: 34474,
      boot_delta_ms: 51805,
      post_median_ms: 18500,
      post_delta_ms: 51400,
      verdict: "insufficient",
    };
  }

  // ?unmeasured=1：让「本轮没量到的项」出现，量未测量卡与它的出口按钮。
  if (params.get("unmeasured") === "1") {
    data.run_health_checkup.unmeasured = [
      { key: "temp_files", action: "cleanup" },
      { key: "startup", action: "tools-startup" },
    ];
  }

  // ?lastclear=fail：临时文件那一条是「清过但没做成」，同时让工具页那项（系统占用）
  // 也做成过一次——于是同屏只有「本页能重来」与「清过」两种行，便于对照按钮只出现在失败行。
  if (params.get("lastclear") === "fail") {
    data.cleanup_log_last_clears = data.cleanup_log_last_clears.concat([
      { key: "temp_files", at: now - 86400, bytes: 0, ok: false, source: "manual" },
    ]);
  }

  // ?lastclear=failtool：这次让工具页的 WSL 压缩没做成 —— 失败行给的是「去工具页」，不是重试按钮。
  if (params.get("lastclear") === "failtool") {
    data.cleanup_log_last_clears = data.cleanup_log_last_clears.concat([
      { key: "wsl_compact", at: now - 3 * 3600, bytes: 0, ok: false, source: "manual" },
    ]);
  }

  // ?lastclear=none：账里一条都没有 —— 各行都写「从未清理」，概览也没有近 30 天那一行。
  if (params.get("lastclear") === "none") {
    data.cleanup_log_last_clears = [];
    data.cleanup_log_summary = Object.assign({}, data.cleanup_log_summary, {
      manual_bytes: 0,
      manual_entries: 0,
    });
  }

  // 事件通道：Tauri 2 的 listen 走 invoke('plugin:event|listen') + transformCallback 生成的
  // 回调号，回调形如 window['_<id>']({event, id, payload})。清理进度要靠它，不能只 reject。
  var eventHandlers = {};
  var cleanupTimers = [];

  // 启动项清单在会话里是可变的：行内开关改 disabled、移除会少一条。
  // 复制一份给 invoke 读写，data 里那份指向同一个数组。
  var startupItems = data.query_startup_items.slice();
  data.query_startup_items = startupItems;

  // 计划任务与服务清单同样可变：行内开关改的就是这两份。
  var mockTasks = data.query_scheduled_tasks.slice();
  data.query_scheduled_tasks = mockTasks;
  var mockServices = data.query_services.slice();
  data.query_services = mockServices;

  // 处置账只存「账上记了什么」（处置动作、想要的值、原值），结论一律现算：
  // 手填 verdict 迟早和真跑判据相反（台账 DT-2374），截图会包庇满屏假结论。
  var deedBook = null;

  var BOOT_AT = "2026-12-19T11:04:01.901Z";
  var EARLIER_BOOT = "2026-12-18T09:12:44.000Z";

  /** 三类账的种子：每类都要凑出 kept / undone / unknown，且世界状态与之自洽。 */
  function seedDeeds() {
    return [
      { kind: "startup", id: "hklm_wow_run:LegacyHelper", name: "LegacyHelper", image: "helper32.exe", action: "disable", boot_at: EARLIER_BOOT, total_ms: 2600, at: 1798000000 },
      { kind: "startup", id: "hklm_run:LenovoVantage", name: "Lenovo Vantage Service Launcher", image: "lenovovantagelauncher.exe", action: "disable", boot_at: EARLIER_BOOT, total_ms: 7700, at: 1798000010 },
      { kind: "startup", id: "hkcu_run:Thunder", name: "Thunder", image: "thunder.exe", action: "disable", boot_at: EARLIER_BOOT, total_ms: 4100, at: 1798000020 },
      { kind: "startup", id: "hkcu_run:OneDrive", name: "OneDrive", image: "onedrive.exe", action: "disable", boot_at: BOOT_AT, total_ms: 2900, at: 1798000030 },
      { kind: "startup", id: "hkcu_startup:Steam", name: "Steam", image: "steam.exe", action: "disable", boot_at: EARLIER_BOOT, total_ms: null, at: 1798000040 },
      { kind: "startup", id: "hklm_startup:SecurityHealth", name: "SecurityHealth", image: null, action: "disable", boot_at: EARLIER_BOOT, total_ms: null, at: 1798000050 },
      { kind: "task", id: "\\wetype\\wetypeupdatetask", name: "WeTypeUpdateTask", image: "wetype_update.exe", action: "disable", want: "disabled", from: "enabled", boot_at: "", total_ms: null, at: 1798000060 },
      { kind: "task", id: "\\onedrive\\onedrivestandaloneupdater", name: "OneDriveStandaloneUpdater", image: "onedrive.exe", action: "disable", want: "disabled", from: "enabled", boot_at: "", total_ms: null, at: 1798000070 },
      { kind: "task", id: "\\microsoft\\windows\\desktop window manager\\dwmperf", name: "DwmPerf", image: "dwm.exe", action: "disable", want: "", from: "", boot_at: "", total_ms: null, at: 1798000080 },
      { kind: "service", id: "diagtrack", name: "Connected User Experiences and Telemetry", image: null, action: "disable_start", want: "disabled", from: "auto", boot_at: "", total_ms: null, at: 1798000090 },
      { kind: "service", id: "spooler", name: "Print Spooler", image: "spoolsv.exe", action: "disable_start", want: "disabled", from: "auto", boot_at: "", total_ms: null, at: 1798000100 },
      { kind: "service", id: "wsearch", name: "Windows Search", image: "searchindexer.exe", action: "disable_start", want: "", from: "", boot_at: "", total_ms: null, at: 1798000110 },
    ];
  }

  /** 与 Rust `startup_deed::verdict_of` 同一套判据：改了这边必须同步那边。 */
  function verdictOf(deed) {
    if (deed.kind === "task") {
      var t = mockTasks.filter(function (x) {
        return x.path.toLowerCase() === deed.id;
      })[0];
      if (!t || !deed.want) return t ? "unknown" : "undone";
      if (deed.want === "enabled") return "undone";
      return t.enabled ? "undone" : "kept";
    }
    if (deed.kind === "service") {
      var s = mockServices.filter(function (x) {
        return x.name.toLowerCase() === deed.id;
      })[0];
      if (!s || !deed.want) return s ? "unknown" : "undone";
      if (deed.want === "auto") return "undone";
      if (deed.want === "disabled") return s.start_type === "disabled" ? "kept" : "undone";
      if (deed.want === "demand")
        return s.start_type === "demand" || s.start_type === "disabled" ? "kept" : "undone";
      return "unknown";
    }
    var item = startupItems.filter(function (x) {
      return x.id === deed.id;
    })[0];
    // 启动项：账上写了关，清单里却还是启用的 → 被人改回来了。
    var reverted = deed.action === "disable" ? !!(item && !item.disabled) : !!item;
    if (reverted) return "undone";
    if (!deed.image) return "unknown";
    if (BOOT_AT === deed.boot_at) return "pending";
    return Object.prototype.hasOwnProperty.call(BOOT_COSTS, deed.image) ? "still" : "kept";
  }

  /** 按类出账：只算这一类，别类的账不参与，也不互相污染。 */
  function ledgerOfKind(kind) {
    if (!deedBook) deedBook = seedDeeds();
    var rows = deedBook
      .filter(function (d) {
        return d.kind === kind;
      })
      .map(function (d) {
        var verdict = verdictOf(d);
        var cost = d.image && BOOT_COSTS[d.image];
        return {
          id: d.id,
          name: d.name,
          image: d.image || null,
          kind: d.kind,
          action: d.action,
          from: d.from || "",
          want: d.want || "",
          at: d.at,
          verdict: verdict,
          seen_ms: verdict === "still" && cost ? cost[0] : null,
          saved_ms: verdict === "kept" && d.kind === "startup" ? d.total_ms : null,
          boot_at: BOOT_AT,
        };
      });
    return deedLedgerOf(rows);
  }

  /** 写一笔账：同一个对象只留最新一笔，结论留给 verdictOf 现算。 */
  function recordDeed(entry) {
    if (!deedBook) deedBook = seedDeeds();
    deedBook = deedBook.filter(function (d) {
      return !(d.kind === entry.kind && d.id === entry.id);
    });
    deedBook.unshift(
      Object.assign(
        { image: null, from: "", want: "", boot_at: "", total_ms: null, at: 1798001200 },
        entry
      )
    );
  }

  /** 按账本现算回执的汇总，省得每加一笔手改计数。 */
  function deedLedgerOf(receipts) {
    var ledger = {
      receipts: receipts,
      pending: 0,
      kept: 0,
      still: 0,
      undone: 0,
      unknown: 0,
      saved_ms: 0,
      waiting_ms: 0,
    };
    receipts.forEach(function (r) {
      if (r.verdict === "kept") {
        ledger.kept += 1;
        ledger.saved_ms += r.saved_ms || 0;
      } else if (r.verdict === "still") ledger.still += 1;
      else if (r.verdict === "pending") ledger.pending += 1;
      else if (r.verdict === "undone") ledger.undone += 1;
      else ledger.unknown += 1;
    });
    return ledger;
  }

  // 开机账里逐应用的读数（真机 101 事件）：镜像名小写 → [总耗时, 多花]。
  // 不在这里的镜像就是「那次开机没记到它」，前端留空，不写 0 秒。
  var BOOT_COSTS = {
    "msedge.exe": [63170, 58170],
    "doubao.exe": [44689, 39689],
    "wetype_update.exe": [12584, 7584],
    "dwm.exe": [10639, 5639],
    "wmiprvse.exe": [8971, 3971],
    "thunder.exe": [5230, 4230],
    "rundll32.exe": [4120, 2120],
  };

  // 与 Rust 侧 image_of 同规则：取第一段像可执行文件的 token；壳（cmd/rundll32…）
  // 继续往后找，找不到才用壳本身。两处规则一旦漂移，截图里的耗时会整体错位。
  function imageOfCommand(line) {
    var shells = [
      "cmd.exe",
      "powershell.exe",
      "pwsh.exe",
      "wscript.exe",
      "cscript.exe",
      "rundll32.exe",
      "mshta.exe",
    ];
    var exts = [".exe", ".com", ".bat", ".cmd", ".lnk"];
    var rest = String(line || "").trim();
    var host = null;
    while (rest) {
      rest = rest.replace(/^\s+/, "");
      if (!rest) break;
      var token;
      var tail;
      if (rest.charAt(0) === '"') {
        var end = rest.indexOf('"', 1);
        if (end < 0) {
          token = rest.slice(1);
          tail = "";
        } else {
          token = rest.slice(1, end);
          tail = rest.slice(end + 1);
        }
      } else {
        var m = rest.match(/^\S+/);
        token = m ? m[0] : rest;
        tail = rest.slice(token.length);
      }
      rest = tail;
      var parts = token.split(/[\\/]/);
      var base = (parts[parts.length - 1] || "").replace(/"/g, "").toLowerCase();
      if (!base) continue;
      var isExe = exts.some(function (e) {
        return base.slice(-e.length) === e;
      });
      if (!isExe) continue;
      if (shells.indexOf(base) >= 0) {
        host = base;
        continue;
      }
      return base;
    }
    return host;
  }

  // ---- 流量监控（CK8 准备态 / 等待态 / 离线完成态）----
  var trafficPcapPath = wantLong
    ? "D:\\Captures\\2026-12-30-evening-long-capture-session-with-nested-directory\\Quarterly-Business-Review-Archive-2019-2024-consolidated-master-copy-final-approved-v12.pcap"
    : "D:\\Captures\\office-evening.pcap";

  var trafficAdapters = [
    {
      device: "\\Device\\NPF_{7E2B5C1A-1111-4A2B-9C3D-000000000001}",
      guid: "{7E2B5C1A-1111-4A2B-9C3D-000000000001}",
      name: "WLAN",
      description: wantLong
        ? "Intel(R) Wi-Fi 6E AX211 160MHz Wireless Network Adapter (with an unusually long vendor description string for overflow checks)"
        : "Intel(R) Wi-Fi 6E AX211 160MHz",
      mac: "AA:BB:CC:DD:EE:01",
      addresses: ["192.168.31.84", "fe80::a1b2:c3d4:e5f6:7081"],
      isLoopback: false,
      isUp: true,
    },
    {
      device: "\\Device\\NPF_{7E2B5C1A-1111-4A2B-9C3D-000000000002}",
      guid: "{7E2B5C1A-1111-4A2B-9C3D-000000000002}",
      name: "以太网",
      description: "Realtek PCIe 2.5GbE Family Controller",
      mac: "AA:BB:CC:DD:EE:02",
      addresses: wantLong
        ? ["169.254.201.177", "fe80::b2c3:d4e5:f6a7:8092"]
        : ["169.254.201.177"],
      isLoopback: false,
      isUp: false,
    },
    {
      device: "\\Device\\NPF_Loopback",
      guid: "",
      name: "回环",
      description: "Microsoft KM-TEST Loopback Adapter",
      mac: "02:00:4C:4F:4F:50",
      addresses: ["127.0.0.1", "::1"],
      isLoopback: true,
      isUp: true,
    },
  ];
  function trafficStatusMock() {
    if (wantTraffic === "nodriver" || wantTraffic === "file-nodriver") {
      return {
        npcapReady: false,
        version: "",
        dllPath: "C:\\Windows\\System32\\Npcap\\wpcap.dll",
        error: "未找到 wpcap.dll，系统可能尚未安装 Npcap",
        adapters: [],
      };
    }
    return {
      npcapReady: true,
      version: "1.79",
      dllPath: "C:\\Windows\\System32\\Npcap\\wpcap.dll",
      error: "",
      adapters: trafficAdapters,
    };
  }  // 收藏 mock 状态（供概览星标 / 仅收藏过滤使用）。
  var trafficFavoritesMock = {
    hosts: ["142.250.72.14"],
    services: ["HTTPS"],
    programs: ["chrome.exe"],
  };
  var trafficGeneralMock = {
    countryMmdb: "C:\\Users\\Tyler Zhang\\AppData\\Roaming\\Dockio\\traffic\\country.mmdb",
    asnMmdb: "C:\\Users\\Tyler Zhang\\AppData\\Roaming\\Dockio\\traffic\\asn.mmdb",
    blacklistPath: "C:\\Users\\Tyler Zhang\\AppData\\Roaming\\Dockio\\traffic\\blacklist.txt",
  };
  var trafficNotifyMock = {
    volume: 70,
    thresholdEnabled: true,
    thresholdUnit: "bytes",
    thresholdValue: 1048576,
    favoritesEnabled: true,
    blacklistEnabled: true,
    soundThreshold: "gulp",
    soundFavorites: "pop",
    soundBlacklist: "swish",
    channelSystem: true,
    channelTrayBadge: true,
    channelCenter: true,
    channelSound: true,
    webhookEnabled: false,
    webhookUrl: "",
  };
  var trafficNotifyEventsMock = null;
  var trafficNotifySeqMock = 5;
  function trafficNotifySeed() {
    if (params.get("notify") === "rules-off") {
      trafficNotifyMock.thresholdEnabled = false;
      trafficNotifyMock.favoritesEnabled = false;
      trafficNotifyMock.blacklistEnabled = false;
      trafficNotifyMock.thresholdUnit = "bytes";
      trafficNotifyMock.thresholdValue = 0;
      trafficNotifyMock.volume = 0;
      trafficNotifyMock.channelSound = false;
      trafficNotifyMock.soundThreshold = "none";
      trafficNotifyMock.soundFavorites = "none";
      trafficNotifyMock.soundBlacklist = "none";
    }
    var scenario = params.get("notify") || "events";
    if (scenario === "rules-off" || scenario === "waiting") return [];
    var anchor = Date.now();
    var hosts = [
      { name: "142.250.72.14", bytes: 73400320, share: 48 },
      { name: "111.30.185.34", bytes: 41943040, share: 27 },
      { name: "140.82.113.4", bytes: 23068672, share: 15 },
      { name: "88.198.24.11", bytes: 15728640, share: 10 },
    ];
    var services = [
      { name: "HTTPS", bytes: 83886080, share: 54 },
      { name: "QUIC", bytes: 39845888, share: 26 },
      { name: "DNS", bytes: 18874368, share: 12 },
      { name: "SSH", bytes: 12582912, share: 8 },
    ];
    var baseEvent = function (seq, kind, over) {
      var ev = {
        id: "n" + seq,
        seq: seq,
        kind: kind,
        enhanced: false,
        timestampMs: anchor - 4000,
        read: true,
        thresholdValue: 0,
        observedValue: 0,
        thresholdUnit: "bytes",
        direction: "",
        hosts: [],
        services: [],
        favoriteKind: "",
        favoriteName: "",
        connectionId: "",
        bytes: 0,
        remoteIp: "",
        remotePort: 0,
        service: "",
        program: "",
      };
      for (var k in over) ev[k] = over[k];
      return ev;
    };
    var seed = [
      baseEvent(5, "threshold", {
        enhanced: true,
        timestampMs: anchor - 5000,
        read: false,
        thresholdValue: 1048576,
        observedValue: 1216348,
        thresholdUnit: "bytes",
        hosts: hosts,
        services: services,
      }),
      baseEvent(4, "blacklist", {
        timestampMs: anchor - 18000,
        read: false,
        connectionId: "TCP|3",
        bytes: 5242880,
        remoteIp: "140.82.113.4",
        remotePort: 443,
        service: "HTTPS",
        program: "chrome.exe",
      }),
      baseEvent(3, "favorite", {
        timestampMs: anchor - 42000,
        read: true,
        favoriteKind: "host",
        favoriteName: "142.250.72.14",
        connectionId: "TCP|1",
        bytes: 96468992,
        remoteIp: "142.250.72.14",
        remotePort: 443,
        service: "HTTPS",
        program: "chrome.exe",
      }),
      baseEvent(2, "newProtocol", {
        enhanced: true,
        timestampMs: anchor - 65000,
        read: true,
        connectionId: "UDP|2",
        bytes: 6291456,
        remoteIp: "111.30.185.34",
        remotePort: 443,
        service: "QUIC",
        program: "msedge.exe",
      }),
      baseEvent(1, "nearThreshold", {
        enhanced: true,
        timestampMs: anchor - 90000,
        read: true,
        thresholdValue: 1048576,
        observedValue: 880000,
        thresholdUnit: "bytes",
        direction: "out",
      }),
    ];
    if (scenario !== "full") return seed;
    var full = [];
    for (var fi = 0; fi < 30; fi += 1) {
      var seq = 30 - fi;
      var mod = fi % 5;
      if (mod === 1) {
        full.push(
          baseEvent(seq, "blacklist", {
            timestampMs: anchor - fi * 3200 - 500,
            read: fi > 8,
            connectionId: "TCP|3",
            bytes: 5242880 + fi * 4096,
            remoteIp: "140.82.113.4",
            remotePort: 443,
            service: "HTTPS",
            program: "chrome.exe",
          })
        );
      } else if (mod === 2) {
        full.push(
          baseEvent(seq, "favorite", {
            timestampMs: anchor - fi * 3200 - 500,
            read: true,
            favoriteKind: "host",
            favoriteName: "142.250.72.14",
            connectionId: "TCP|1",
            bytes: 96468992,
            remoteIp: "142.250.72.14",
            remotePort: 443,
            service: "HTTPS",
            program: "chrome.exe",
          })
        );
      } else if (mod === 3) {
        full.push(
          baseEvent(seq, "newProtocol", {
            enhanced: true,
            timestampMs: anchor - fi * 3200 - 500,
            read: true,
            connectionId: "UDP|2",
            bytes: 6291456,
            remoteIp: "111.30.185.34",
            remotePort: 443,
            service: "QUIC",
            program: "msedge.exe",
          })
        );
      } else if (mod === 4) {
        full.push(
          baseEvent(seq, "nearThreshold", {
            enhanced: true,
            timestampMs: anchor - fi * 3200 - 500,
            read: true,
            thresholdValue: 1048576,
            observedValue: 880000,
            thresholdUnit: "bytes",
            direction: fi % 10 === 4 ? "in" : "out",
          })
        );
      } else {
        full.push(
          baseEvent(seq, "threshold", {
            enhanced: true,
            timestampMs: anchor - fi * 3200 - 500,
            read: fi > 8,
            thresholdValue: 1048576,
            observedValue: 1216348,
            thresholdUnit: "bytes",
            hosts: hosts,
            services: services,
          })
        );
      }
    }
    return full;
  }
  function trafficNotifyListMock() {
    if (trafficNotifyEventsMock === null) trafficNotifyEventsMock = trafficNotifySeed();
    return trafficNotifyEventsMock.map(function (ev) {
      var copy = {};
      for (var k in ev) copy[k] = ev[k];
      copy.hosts = (ev.hosts || []).map(function (r) {
        return { name: r.name, bytes: r.bytes, share: r.share };
      });
      copy.services = (ev.services || []).map(function (r) {
        return { name: r.name, bytes: r.bytes, share: r.share };
      });
      return copy;
    });
  }
  function trafficDataStatus(kind, path) {
    if (!path) {
      return { path: "", loaded: false, error: "", updatedDate: "", count: 0 };
    }
    if (kind === "country" || kind === "asn") {
      var geoOk = params.get("noGeoDb") !== "1";
      return {
        path: path,
        loaded: geoOk,
        error: "",
        updatedDate: geoOk ? "2026-12-01" : "",
        count: geoOk ? (kind === "country" ? 123456 : 54321) : 0,
      };
    }
    if (params.get("blacklistError") === "1") {
      return {
        path: path,
        loaded: false,
        error: "第 3 行格式无效：期望 IP 或 CIDR",
        updatedDate: "",
        count: 0,
      };
    }
    return { path: path, loaded: true, error: "", updatedDate: "", count: 128 };
  }
  function trafficSettingsViewMock() {
    if (trafficNotifyEventsMock === null) trafficNotifyListMock();
    var running =
      wantTraffic === "running" || wantTraffic === "running-paused" || wantTraffic === "waiting";
    var readOnly = params.get("settingsEditable") === "1" ? false : running;
    return {
      countryMmdb: trafficGeneralMock.countryMmdb,
      asnMmdb: trafficGeneralMock.asnMmdb,
      blacklistPath: trafficGeneralMock.blacklistPath,
      notify: {
        volume: trafficNotifyMock.volume,
        thresholdEnabled: trafficNotifyMock.thresholdEnabled,
        thresholdUnit: trafficNotifyMock.thresholdUnit,
        thresholdValue: trafficNotifyMock.thresholdValue,
        favoritesEnabled: trafficNotifyMock.favoritesEnabled,
        blacklistEnabled: trafficNotifyMock.blacklistEnabled,
        soundThreshold: trafficNotifyMock.soundThreshold,
        soundFavorites: trafficNotifyMock.soundFavorites,
        soundBlacklist: trafficNotifyMock.soundBlacklist,
        channelSystem: trafficNotifyMock.channelSystem,
        channelTrayBadge: trafficNotifyMock.channelTrayBadge,
        channelCenter: trafficNotifyMock.channelCenter,
        channelSound: trafficNotifyMock.channelSound,
        webhookEnabled: trafficNotifyMock.webhookEnabled,
        webhookUrl: trafficNotifyMock.webhookUrl,
      },
      favorites: {
        hosts: trafficFavoritesMock.hosts.slice(),
        services: trafficFavoritesMock.services.slice(),
        programs: trafficFavoritesMock.programs.slice(),
      },
      readOnly: readOnly,
      countryStatus: trafficDataStatus("country", trafficGeneralMock.countryMmdb),
      asnStatus: trafficDataStatus("asn", trafficGeneralMock.asnMmdb),
      blacklistStatus: trafficDataStatus("blacklist", trafficGeneralMock.blacklistPath),
    };
  }
  var trafficInMB = [0.55, 0.7, 0.65, 0.9, 1.25, 1.0, 1.2, 1.65, 1.4, 1.8, 2.1, 1.9, 1.6, 1.75, 2.3, 2.05, 1.75, 2.1, 2.45, 2.15, 2.25, 2.4];
  var trafficOutMB = [0.2, 0.28, 0.24, 0.32, 0.46, 0.38, 0.42, 0.56, 0.48, 0.65, 0.76, 0.62, 0.52, 0.58, 0.82, 0.68, 0.58, 0.72, 0.86, 0.7, 0.64, 0.66];
  function trafficCurve(arr, i, total) {
    var pos = (i / Math.max(1, total - 1)) * (arr.length - 1);
    var lo = Math.floor(pos);
    var hi = Math.min(arr.length - 1, lo + 1);
    var frac = pos - lo;
    return arr[lo] + (arr[hi] - arr[lo]) * frac;
  }
  function trafficHistory(elapsedMs, count) {
    var out = [];
    for (var i = 0; i < count; i += 1) {
      var inMb = trafficCurve(trafficInMB, i, count);
      var outMb = trafficCurve(trafficOutMB, i, count);
      out.push({
        tMs: Math.max(0, elapsedMs - (count - 1 - i) * 1000),
        inBps: Math.round(inMb * 1048576 * 8),
        outBps: Math.round(outMb * 1048576 * 8),
        inPps: Math.round(520 + inMb * 430 + (i % 5) * 7),
        outPps: Math.round(120 + outMb * 360 + (i % 3) * 5),
      });
    }
    return out;
  }
  var trafficConnDemo = (function () {
    var anchorNow = Date.now();
    return function trafficConnDemo(over) {
      var base = {
        id: "TCP|192.168.31.84|50000|142.250.72.14|443",
        direction: "in",
        localIp: "192.168.31.84",
        localPort: 50000,
        remoteIp: "142.250.72.14",
        remotePort: 443,
        protocol: "TCP",
        service: "HTTPS",
        program: "chrome.exe",
        programPath: "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
        pid: 4242,
        bytesIn: 1048576,
        bytesOut: 131072,
        packets: 1200,
        rateBps: 1048576,
        ratePps: 80,
        avgBps: 65536,
        firstSeenMs: anchorNow - 393000,
        lastSeenMs: anchorNow - 1500,
        messages: [
          "TCP SYN",
          "TCP SYN-ACK",
          "TCP ACK",
          "TLS ClientHello",
          "TLS ServerHello",
          "TLS Application Data",
          "TCP FIN",
        ],
        countryCode: "US",
        countryName: "美国",
        asn: 15169,
        asnOrg: "GOOGLE-ASN",
        blacklisted: false,
      };
      for (var k in over) base[k] = over[k];
      return base;
    };
  })();
  function trafficDemoData() {
    return {
      hosts: [
        { name: "142.250.72.14", rateBps: 11115724, ratePps: 640, totalBytes: 96468992, packets: 72000, connections: 4, rateShare: 44, packetRateShare: 47, byteShare: 50, packetShare: 54 },
        { name: "111.30.185.34", rateBps: 6417612, ratePps: 360, totalBytes: 52428800, packets: 39000, connections: 3, rateShare: 25, packetRateShare: 26, byteShare: 27, packetShare: 29 },
        { name: "140.82.113.4", rateBps: 4026531, ratePps: 230, totalBytes: 22020096, packets: 14000, connections: 2, rateShare: 16, packetRateShare: 17, byteShare: 11, packetShare: 11 },
        { name: "88.198.24.11", rateBps: 2222412, ratePps: 130, totalBytes: 6291456, packets: 3000, connections: 1, rateShare: 9, packetRateShare: 10, byteShare: 3, packetShare: 2 },
        { name: "149.154.167.50", rateBps: 1551585, ratePps: 90, totalBytes: 4194304, packets: 2500, connections: 2, rateShare: 6, packetRateShare: 7, byteShare: 2, packetShare: 2 },
      ],
      services: [
        { name: "HTTPS", rateBps: 11744922, ratePps: 680, totalBytes: 101711872, packets: 76000, connections: 8, rateShare: 47, packetRateShare: 49, byteShare: 53, packetShare: 57 },
        { name: "QUIC", rateBps: 6512236, ratePps: 365, totalBytes: 54525952, packets: 40000, connections: 4, rateShare: 26, packetRateShare: 26, byteShare: 28, packetShare: 30 },
        { name: "HTTP", rateBps: 2222412, ratePps: 130, totalBytes: 8388608, packets: 4000, connections: 2, rateShare: 9, packetRateShare: 9, byteShare: 4, packetShare: 3 },
        { name: "DNS", rateBps: 1971041, ratePps: 120, totalBytes: 3145728, packets: 3200, connections: 6, rateShare: 8, packetRateShare: 9, byteShare: 2, packetShare: 2 },
        { name: "SSH", rateBps: 1027768, ratePps: 60, totalBytes: 2097152, packets: 1500, connections: 1, rateShare: 4, packetRateShare: 4, byteShare: 1, packetShare: 1 },
      ],
      programs: [
        { name: "chrome.exe", rateBps: 11324524, ratePps: 650, totalBytes: 102236160, packets: 76000, connections: 5, rateShare: 45, packetRateShare: 46, byteShare: 53, packetShare: 57 },
        { name: "msedge.exe", rateBps: 6333363, ratePps: 360, totalBytes: 48234496, packets: 36000, connections: 4, rateShare: 25, packetRateShare: 26, byteShare: 25, packetShare: 27 },
        { name: "Telegram.exe", rateBps: 4112646, ratePps: 230, totalBytes: 20447232, packets: 13000, connections: 2, rateShare: 16, packetRateShare: 16, byteShare: 11, packetShare: 10 },
        { name: "Dockio.exe", rateBps: 1845790, ratePps: 110, totalBytes: 4194304, packets: 2500, connections: 3, rateShare: 7, packetRateShare: 8, byteShare: 2, packetShare: 2 },
        { name: "?", rateBps: 503316, ratePps: 30, totalBytes: 94208, packets: 400, connections: 1, rateShare: 2, packetRateShare: 2, byteShare: 1, packetShare: 1 },
      ],
      connections: [
        trafficConnDemo({}),
        trafficConnDemo({ id: "TCP|1", remoteIp: "142.250.72.14", localPort: 52344, rateBps: 6291456, packets: 42000 }),
        trafficConnDemo({ id: "UDP|2", protocol: "UDP", service: "QUIC", remoteIp: "111.30.185.34", remotePort: 443, program: "msedge.exe", pid: 5150, countryCode: "CN", countryName: "中国", asn: 45090, asnOrg: "TENCENT-NET-AP" }),
        trafficConnDemo({ id: "TCP|3", remoteIp: "140.82.113.4", remotePort: 443, program: "chrome.exe", countryCode: "US", countryName: "美国", asn: 36459, asnOrg: "GITHUB" }),
        trafficConnDemo({ id: "UDP|4", protocol: "UDP", service: "DNS", remoteIp: "223.5.5.5", remotePort: 53, program: "svchost.exe", pid: 1200, countryCode: "CN", countryName: "中国", asn: 37963, asnOrg: "ALIBABA-CN-NET" }),
        trafficConnDemo({ id: "TCP|5", remoteIp: "149.154.167.50", remotePort: 443, program: "Telegram.exe", pid: 6820, countryCode: "SG", countryName: "新加坡", asn: 62041, asnOrg: "TELEGRAM" }),
        trafficConnDemo({ id: "TCP|6", remoteIp: "185.199.108.153", remotePort: 443, program: "?", pid: 0, countryCode: "US", countryName: "美国", asn: 54113, asnOrg: "FASTLY" }),
        trafficConnDemo({ id: "TCP|7", remoteIp: "88.198.24.11", remotePort: 22, protocol: "TCP", service: "SSH", program: "code.exe", pid: 7372, countryCode: "DE", countryName: "德国", asn: 24940, asnOrg: "HETZNER-AS" }),
        trafficConnDemo({ id: "TCP|8", remoteIp: "151.101.1.69", remotePort: 443, protocol: "TCP", service: "HTTPS", program: "msedge.exe", pid: 5150, countryCode: "US", countryName: "美国", asn: 54113, asnOrg: "FASTLY" }),
        trafficConnDemo({ id: "TCP|9", remoteIp: "23.215.0.136", remotePort: 80, protocol: "TCP", service: "HTTP", program: "Dockio.exe", pid: 8848, countryCode: "US", countryName: "美国", asn: 20940, asnOrg: "AKAMAI-ASN1" }),
        trafficConnDemo({ id: "TCP|10", remoteIp: "142.250.72.14", remotePort: 443, protocol: "TCP", service: "HTTPS", program: "Dockio.exe", pid: 8848, countryCode: "US", countryName: "美国", asn: 15169, asnOrg: "GOOGLE-ASN" }),
        trafficConnDemo({ id: "TCP|11", remoteIp: "149.154.167.50", remotePort: 443, protocol: "TCP", service: "HTTPS", program: "Telegram.exe", pid: 6820, countryCode: "SG", countryName: "新加坡", asn: 62041, asnOrg: "TELEGRAM" }),
      ],
    };
  }
  function trafficSortKey(rankBy) {
    if (rankBy === "packetRate") return "ratePps";
    if (rankBy === "total") return "totalBytes";
    if (rankBy === "packets") return "packets";
    return "rateBps";
  }
  function trafficRanked(snap, rankBy) {
    var key = trafficSortKey(rankBy);
    var sortRows = function (rows) {
      return rows.slice().sort(function (a, b) {
        return (b[key] - a[key]) || a.name.localeCompare(b.name);
      });
    };
    snap.rankBy = rankBy || "rate";
    snap.topHosts = sortRows(snap.topHosts || []);
    snap.topServices = sortRows(snap.topServices || []);
    snap.topPrograms = sortRows(snap.topPrograms || []);
    return snap;
  }
  function trafficBase(over) {
    var base = {
      running: false,
      paused: false,
      error: "",
      device: "",
      adapterName: "",
      adapterDesc: "",
      localAddresses: [],
      linkType: "",
      bpf: "",
      pcapPath: "",
      startedAtMs: Date.now() - 125000,
      elapsedMs: 125000,
      totalBytes: 0,
      inboundBytes: 0,
      outboundBytes: 0,
      totalPackets: 0,
      inboundPackets: 0,
      outboundPackets: 0,
      droppedPackets: 0,
      currentInBps: 0,
      currentOutBps: 0,
      history: [],
      connections: [],
      topHosts: [],
      topServices: [],
      topPrograms: [],
      rankBy: "rate",
      programSupported: true,
      source: "device",
      filePath: "",
      fileSize: 0,
    };
    for (var k in over) base[k] = over[k];
    return base;
  }
  function trafficSnap(scenario) {
    var wlan = trafficAdapters[0];
    if (scenario === "waiting") {
      return trafficBase({
        running: true,
        device: wlan.device,
        adapterName: wlan.name,
        adapterDesc: wlan.description,
        localAddresses: wlan.addresses,
      });
    }
    if (scenario === "waiting-file") {
      return trafficBase({
        running: true,
        source: "file",
        filePath: trafficPcapPath,
        fileSize: 73400320,
        linkType: "",
        programSupported: false,
      });
    }
    var demo = trafficDemoData();
    if (scenario === "file-done") {
      var fileConnections = demo.connections.map(function (c) {
        var copy = {};
        for (var k in c) copy[k] = c[k];
        copy.program = "-";
        copy.programPath = "";
        copy.pid = 0;
        return copy;
      });
      return trafficBase({
        running: false,
        source: "file",
        filePath: trafficPcapPath,
        fileSize: 73400320,
        linkType: "Ethernet",
        totalBytes: 104857600,
        inboundBytes: 80000000,
        outboundBytes: 24857600,
        totalPackets: 92140,
        inboundPackets: 70000,
        outboundPackets: 22140,
        droppedPackets: 0,
        currentInBps: 0,
        currentOutBps: 0,
        history: [],
        connections: fileConnections,
        topHosts: demo.hosts,
        topServices: demo.services,
        topPrograms: [],
        programSupported: false,
      });
    }
    if (scenario === "running" || scenario === "running-paused") {
      var elapsed = 393000;
      var history = trafficHistory(elapsed, 60);
      var last = history[history.length - 1];
      return trafficBase({
        running: true,
        paused: scenario === "running-paused",
        device: wlan.device,
        adapterName: wlan.name,
        adapterDesc: wlan.description,
        localAddresses: wlan.addresses,
        linkType: "Ethernet",
        bpf: "tcp port 443 or udp port 53",
        pcapPath: "D:\\Captures\\dockio-20261231-1432.pcap",
        startedAtMs: Date.now() - elapsed,
        elapsedMs: elapsed,
        totalBytes: 193567129,
        inboundBytes: 149002650,
        outboundBytes: 44564479,
        totalPackets: 132480,
        inboundPackets: 101200,
        outboundPackets: 31280,
        droppedPackets: 3,
        currentInBps: last.inBps,
        currentOutBps: last.outBps,
        history: history,
        connections: demo.connections,
        topHosts: demo.hosts,
        topServices: demo.services,
        topPrograms: demo.programs,
        programSupported: true,
      });
    }
    return trafficBase({});
  }  window.__TAURI_INTERNALS__ = {
    metadata: { currentWebview: { windowLabel: "main", label: "main" } },
    transformCallback: function (cb) {
      var id = Math.floor(Math.random() * 1e9);
      window["_" + id] = cb;
      return id;
    },
    invoke: function (cmd, payload) {
      if (cmd === "plugin:event|listen") {
        eventHandlers[payload && payload.event] = payload && payload.handler;
        return Promise.resolve(Math.floor(Math.random() * 1e9));
      }
      if (cmd === "plugin:event|unlisten") return Promise.resolve();

      if (cmd === "traffic_status") return Promise.resolve(trafficStatusMock());
      if (cmd === "traffic_snapshot") {
        var snapScenario =
          wantTraffic === "waiting" ||
          wantTraffic === "waiting-file" ||
          wantTraffic === "running" ||
          wantTraffic === "running-paused" ||
          wantTraffic === "file-done"
            ? wantTraffic
            : "";
        var snapRanked = trafficRanked(trafficSnap(snapScenario), (payload && payload.rankBy) || "rate");
        if (params.get("connMany") === "1") {
          var manyConns = [];
          var baseConns = snapRanked.connections || [];
          for (var connRep = 0; connRep < 4; connRep += 1) {
            for (var connIdx = 0; connIdx < baseConns.length; connIdx += 1) {
              var connCopy = {};
              for (var connKey in baseConns[connIdx]) connCopy[connKey] = baseConns[connIdx][connKey];
              connCopy.id = baseConns[connIdx].id + "#" + connRep;
              connCopy.localPort = (baseConns[connIdx].localPort || 50000) + connRep;
              connCopy.rateBps = Math.round((baseConns[connIdx].rateBps || 0) * (1 - connRep * 0.15));
              connCopy.ratePps = Math.round((baseConns[connIdx].ratePps || 0) * (1 - connRep * 0.15));
              connCopy.bytesIn = Math.round((baseConns[connIdx].bytesIn || 0) * (1 - connRep * 0.15));
              connCopy.bytesOut = Math.round((baseConns[connIdx].bytesOut || 0) * (1 - connRep * 0.15));
              manyConns.push(connCopy);
            }
          }
          snapRanked.connections = manyConns;
        }
        return Promise.resolve(snapRanked);
      }
      if (cmd === "traffic_settings_get") {
        if (params.get("settingsErr") === "1") {
          return Promise.reject(new Error("读取流量监控设置失败：设置文件不可读"));
        }
        return Promise.resolve(trafficSettingsViewMock());
      }
      if (cmd === "traffic_settings_set_general") {
        var runningGeneral =
          wantTraffic === "running" || wantTraffic === "running-paused" || wantTraffic === "waiting";
        if (params.get("settingsEditable") !== "1" && runningGeneral) {
          return Promise.reject(new Error("抓包进行中，常规设置只读；停止监控后可修改并重新开始"));
        }
        var nextGeneral = {
          countryMmdb: String((payload && payload.countryMmdb) || "").trim(),
          asnMmdb: String((payload && payload.asnMmdb) || "").trim(),
          blacklistPath: String((payload && payload.blacklistPath) || "").trim(),
        };
        trafficGeneralMock = nextGeneral;
        return Promise.resolve(trafficSettingsViewMock());
      }
      if (cmd === "traffic_notify_settings_set") {
        var nextNotify = (payload && payload.settings) || {};
        var nVolume = Number(nextNotify.volume);
        if (!Number.isFinite(nVolume)) nVolume = 0;
        nVolume = Math.max(0, Math.min(100, Math.round(nVolume)));
        var nUnit = String(nextNotify.thresholdUnit || "bytes").trim().toLowerCase();
        if (nUnit !== "bits" && nUnit !== "bytes" && nUnit !== "packets") {
          return Promise.reject(new Error("数据阈值单位仅支持 bits / bytes / packets"));
        }
        var nValue = Number(nextNotify.thresholdValue);
        if (!Number.isFinite(nValue) || nValue < 0) {
          return Promise.reject(new Error("数据阈值必须是非负有限数值"));
        }
        if (nextNotify.thresholdEnabled && nValue <= 0) {
          return Promise.reject(new Error("数据阈值必须大于 0"));
        }
        var nSoundOk = function (s) {
          return s === "gulp" || s === "pop" || s === "swish" || s === "none";
        };
        var nSoundThreshold = String(nextNotify.soundThreshold || "gulp").trim().toLowerCase();
        var nSoundFavorites = String(nextNotify.soundFavorites || "pop").trim().toLowerCase();
        var nSoundBlacklist = String(nextNotify.soundBlacklist || "swish").trim().toLowerCase();
        if (!nSoundOk(nSoundThreshold) || !nSoundOk(nSoundFavorites) || !nSoundOk(nSoundBlacklist)) {
          return Promise.reject(new Error("提示音仅支持 gulp / pop / swish / none"));
        }
        trafficNotifyMock = {
          volume: nVolume,
          thresholdEnabled: !!nextNotify.thresholdEnabled,
          thresholdUnit: nUnit,
          thresholdValue: nValue,
          favoritesEnabled: !!nextNotify.favoritesEnabled,
          blacklistEnabled: !!nextNotify.blacklistEnabled,
          soundThreshold: nSoundThreshold,
          soundFavorites: nSoundFavorites,
          soundBlacklist: nSoundBlacklist,
          channelSystem: !!nextNotify.channelSystem,
          channelTrayBadge: !!nextNotify.channelTrayBadge,
          channelCenter: !!nextNotify.channelCenter,
          channelSound: !!nextNotify.channelSound,
          webhookEnabled: !!nextNotify.webhookEnabled,
          webhookUrl: String(nextNotify.webhookUrl || "").trim(),
        };
        return Promise.resolve(trafficSettingsViewMock().notify);
      }
      if (cmd === "traffic_notify_list") {
        return Promise.resolve(trafficNotifyListMock());
      }
      if (cmd === "traffic_notify_mark_read") {
        var markId = payload && payload.id;
        trafficNotifyListMock();
        trafficNotifyEventsMock = trafficNotifyEventsMock.map(function (ev) {
          if (!markId || ev.id === markId) {
            var readCopy = {};
            for (var mk in ev) readCopy[mk] = ev[mk];
            readCopy.read = true;
            return readCopy;
          }
          return ev;
        });
        return Promise.resolve(trafficNotifyListMock());
      }
      if (cmd === "traffic_notify_clear") {
        trafficNotifyEventsMock = [];
        return Promise.resolve([]);
      }
      if (cmd === "traffic_pick_data_file") {
        var pickKind = String((payload && payload.kind) || "");
        if (pickKind === "country") return Promise.resolve("D:\\GeoIP\\GeoLite2-Country.mmdb");
        if (pickKind === "asn") return Promise.resolve("D:\\GeoIP\\GeoLite2-ASN.mmdb");
        if (pickKind === "blacklist") return Promise.resolve("D:\\GeoIP\\blacklist.txt");
        return Promise.reject(new Error("未知的数据文件类型"));
      }
      if (cmd === "traffic_favorites_set") {
        var nextFav = (payload && payload.favorites) || {};
        trafficFavoritesMock = {
          hosts: (nextFav.hosts || []).slice(),
          services: (nextFav.services || []).slice(),
          programs: (nextFav.programs || []).slice(),
        };
        return Promise.resolve({
          hosts: trafficFavoritesMock.hosts.slice(),
          services: trafficFavoritesMock.services.slice(),
          programs: trafficFavoritesMock.programs.slice(),
        });
      }
      if (cmd === "traffic_start") {
        return Promise.resolve(
          trafficSnap(
            wantTraffic === "waiting"
              ? "waiting"
              : wantTraffic === "running-paused"
                ? "running-paused"
                : "running"
          )
        );
      }
      if (cmd === "traffic_start_pcap") {
        return Promise.resolve(trafficSnap(wantTraffic === "file-done" ? "file-done" : "waiting-file"));
      }
      if (cmd === "traffic_pause") {
        return Promise.resolve(
          trafficSnap(payload && payload.paused ? "running-paused" : "running")
        );
      }
      if (cmd === "traffic_stop") return Promise.resolve(trafficSnap(""));
      if (cmd === "traffic_probe_pcap") {
        return Promise.resolve({ fileSize: 73400320, linkType: "Ethernet" });
      }
      if (cmd === "traffic_pick_pcap_file") return Promise.resolve(trafficPcapPath);
      if (cmd === "traffic_export_report") {
        var exportSnap = trafficSnap(wantTraffic === "file-done" ? "file-done" : "running");
        var exportIds = payload && payload.connectionIds;
        var exportRows = Array.isArray(exportIds) ? exportIds.length : exportSnap.connections.length;
        return Promise.resolve({
          path: (payload && payload.path) || "D:\\Captures\\dockio-connections.csv",
          format: (payload && payload.format) || "csv",
          bytes: Math.max(128, exportRows * 96),
          rows: exportRows,
        });
      }
      if (cmd === "traffic_pick_directory") return Promise.resolve("D:\\Captures");
      if (cmd === "write_clipboard_text") return Promise.resolve(null);
      if (cmd === "traffic_connection_detail") {
        var dWantId = payload && payload.connectionId;
        var dScenario =
          wantTraffic === "file-done"
            ? "file-done"
            : wantTraffic === "running-paused"
              ? "running-paused"
              : "running";
        var dSnap = trafficSnap(dScenario);
        var dRow = null;
        for (var di = 0; di < dSnap.connections.length; di += 1) {
          if (dSnap.connections[di].id === dWantId) {
            dRow = dSnap.connections[di];
            break;
          }
        }
        if (!dRow) return Promise.reject(new Error("连接已不在当前会话中"));
        var dHist = [];
        if (dScenario !== "file-done") {
          dHist = trafficHistory(393000, 60).map(function (p) {
            return {
              tMs: p.tMs,
              inBps: Math.round(p.inBps * 0.06),
              outBps: Math.round(p.outBps * 0.035),
              inPps: Math.max(1, Math.round((p.inPps || 0) * 0.02)),
              outPps: Math.max(0, Math.round((p.outPps || 0) * 0.01)),
            };
          });
        }
        var dPeakIn = 0;
        var dPeakOut = 0;
        for (var pi = 0; pi < dHist.length; pi += 1) {
          if (dHist[pi].inBps > dPeakIn) dPeakIn = dHist[pi].inBps;
          if (dHist[pi].outBps > dPeakOut) dPeakOut = dHist[pi].outBps;
        }
        var dDetail = {};
        for (var dk in dRow) dDetail[dk] = dRow[dk];
        dDetail.history = dHist;
        dDetail.peakInBps = dPeakIn;
        dDetail.peakOutBps = dPeakOut;
        return Promise.resolve(dDetail);
      }
      if (cmd === "traffic_ping") {
        if (params.get("detailPingErr") === "1") {
          return Promise.reject(new Error("目标无响应或不可达（ICMP 状态 11010）"));
        }
        if (params.get("detailPingSlow") === "1") {
          return new Promise(function (resolve) {
            setTimeout(function () {
              resolve({
                host: (payload && payload.host) || "",
                ip: (payload && payload.host) || "",
                rttMs: 12,
                timeoutMs: (payload && payload.timeoutMs) || 1000,
              });
            }, 1200);
          });
        }
        return Promise.resolve({
          host: (payload && payload.host) || "",
          ip: (payload && payload.host) || "",
          rttMs: 12,
          timeoutMs: (payload && payload.timeoutMs) || 1000,
        });
      }
      if (cmd === "traffic_open_npcap_download") return Promise.resolve(null);

      // 清理三项回执：回收站与缩略图秒回（真实产品里它们本来就短），
      // 临时文件在 ?cleanup=1 下永不 resolve，并定时发进度——「进行中」才能停在图上。
      if (cmd === "empty_recycle_bin") {
        return Promise.resolve({ size_bytes: binSize, item_count: 104761, drives: [] });
      }
      if (cmd === "cleanup_thumbnail_cache") {
        return Promise.resolve({ size_bytes: thumbSize, file_count: 30 });
      }
      if (cmd === "cleanup_temp_files") {
        if (!wantCleanup) {
          return Promise.resolve({ locked_count: 0, skipped_rule: 0, skipped_rule_bytes: 0 });
        }
        var handlerId = eventHandlers["cleanup:progress"];
        var tempDirs = [
          "C:\\Users\\Tyler Zhang\\AppData\\Local\\Temp",
          "C:\\Users\\Tyler Zhang\\AppData\\Local\\Microsoft\\Windows\\INetCache",
          "C:\\Windows\\Temp",
        ];
        var totalFiles = 246439;
        var tickNo = 0;
        var timer = setInterval(function () {
          tickNo += 1;
          var done = Math.min(totalFiles, tickNo * 9000);
          var cb = window["_" + handlerId];
          if (typeof cb === "function") {
            cb({
              event: "cleanup:progress",
              id: 1,
              payload: {
                target: "temp",
                done: done,
                total: totalFiles,
                label: tempDirs[Math.min(tempDirs.length - 1, Math.floor(tickNo / 8))],
                freed_bytes: Math.round(done * 0.000088 * GB),
              },
            });
          }
        }, 400);
        cleanupTimers.push(timer);
        return new Promise(function () {});
      }

      // 启动项对账：返回与传进来的命令行逐位对应；对不上的位置是 null。
      // ?noboot=1 模拟普通身份——这批事件读不到，只给 elevation_required。
      if (cmd === "startup_boot_costs") {
        if (params.get("noboot") === "1") {
          return Promise.reject(new Error("elevation_required"));
        }
        var lines = (payload && payload.commands) || [];
        // images 与命令行同序：前端靠它认行（体检页跳过来时定位用），
        // 但解析只在这里做一次，别在页面里再写一遍。
        var images = lines.map(function (line) {
          return imageOfCommand(line);
        });
        return Promise.resolve({
          at: "2026-12-19T11:04:01.901Z",
          costs: images.map(function (image) {
            var pair = image && BOOT_COSTS[image];
            if (!pair) return null;
            return { image: image, total_ms: pair[0], extra_ms: pair[1] };
          }),
          images: images,
        });
      }

      // 处置回执：三类的账各算各的，传哪一类只回哪一类。
      // ?deeds=none 模拟从没处置过——空账不许整块渲染。
      if (cmd === "disposal_deeds") {
        var wantKind = (payload && payload.kind) || "startup";
        if (params.get("deeds") === "none") {
          return Promise.resolve({
            receipts: [],
            pending: 0,
            kept: 0,
            still: 0,
            undone: 0,
            unknown: 0,
            saved_ms: 0,
            waiting_ms: 0,
          });
        }
        return Promise.resolve(ledgerOfKind(wantKind));
      }

      // 计划任务行内开关：改的是「下次到点还跑不跑」，改完落一笔账。
      if (cmd === "set_scheduled_task_enabled") {
        var wantTask = payload && payload.path;
        var wantEnabled = !!(payload && payload.enabled);
        var tHit = mockTasks.filter(function (x) {
          return x.path.toLowerCase() === String(wantTask).toLowerCase();
        })[0];
        if (!tHit) return Promise.reject({ code: "not_found", detail: "" });
        if (tHit.needs_admin) return Promise.reject({ code: "denied", detail: "" });
        var tBefore = tHit.enabled;
        tHit.enabled = wantEnabled;
        tHit.state = wantEnabled ? "Ready" : "Disabled";
        recordDeed({
          kind: "task",
          id: tHit.path.toLowerCase(),
          name: tHit.name,
          image: tHit.exec_image || null,
          action: wantEnabled ? "enable" : "disable",
          from: tBefore ? "enabled" : "disabled",
          want: wantEnabled ? "enabled" : "disabled",
        });
        return Promise.resolve({
          path: tHit.path,
          enabled_before: tBefore,
          enabled_after: wantEnabled,
          state_after: tHit.state,
          applied: true,
        });
      }

      // 服务启动类型改写：只动「下次开机起不起」，正在跑的进程不受影响。
      if (cmd === "set_service_start_type") {
        var wantName = String((payload && payload.name) || "");
        var wantType = String((payload && payload.kind) || "");
        var sHit = mockServices.filter(function (x) {
          return x.name.toLowerCase() === wantName.toLowerCase();
        })[0];
        if (!sHit) return Promise.reject({ code: "not_found", detail: "" });
        if (wantType !== "auto" && wantType !== "demand" && wantType !== "disabled") {
          return Promise.reject({ code: "bad_kind", detail: "" });
        }
        if (sHit.start_type === "boot" || sHit.start_type === "system") {
          return Promise.reject({ code: "driver", detail: "" });
        }
        if (sHit.critical && wantType !== "auto") {
          return Promise.reject({ code: "critical", detail: "" });
        }
        if (sHit.start_type === wantType) return Promise.reject({ code: "same_state", detail: "" });
        var sBefore = sHit.start_type;
        sHit.start_type = wantType;
        recordDeed({
          kind: "service",
          id: sHit.name.toLowerCase(),
          name: sHit.display_name,
          image: sHit.image || null,
          action: wantType === "auto" ? "enable" : "disable_start",
          from: sBefore,
          want: wantType,
        });
        return Promise.resolve({
          name: sHit.name,
          display_name: sHit.display_name,
          before: sBefore,
          after: wantType,
          applied: true,
          detail: "from=" + sBefore + ";to=" + wantType,
        });
      }

      // 启动项写操作：行内开关（可逆）与移除（类型确认）共用这份可变清单，
      // 写完按真机口径回读——不 applied 的时候页面要能说出「没落地」。
      if (cmd === "set_startup_enabled" || cmd === "remove_startup_item") {
        var targetId = payload && payload.id;
        var hit = null;
        for (var si = 0; si < startupItems.length; si += 1) {
          if (startupItems[si].id === targetId) {
            hit = startupItems[si];
            break;
          }
        }
        if (!hit) return Promise.reject({ code: "not_found", detail: "" });
        if (!hit.deletable) return Promise.reject({ code: "denied", detail: "" });
        // 处置落账：同一个 id 只留最新一笔，结论交给 verdictOf 现算。
        recordDeed({
          kind: "startup",
          id: hit.id,
          name: hit.name,
          image: imageOfCommand(hit.command),
          action: cmd === "set_startup_enabled" && payload && payload.enabled ? "enable" : "disable",
          boot_at: BOOT_AT,
        });
        if (cmd === "set_startup_enabled") {
          hit.disabled = !(payload && payload.enabled);
          return Promise.resolve({
            id: hit.id,
            name: hit.name,
            removed: false,
            disabled: hit.disabled,
            applied: true,
          });
        }
        startupItems = startupItems.filter(function (x) {
          return x.id !== targetId;
        });
        data.query_startup_items = startupItems;
        return Promise.resolve({
          id: hit.id,
          name: hit.name,
          removed: true,
          disabled: false,
          applied: true,
        });
      }

      if (cmd === "bump_tool_use") {
        var bumpedView = String((payload && payload.view) || "").trim();
        if (!bumpedView) return Promise.reject(new Error("view required"));
        var bumpedTable = {};
        var previousUse = data.get_settings.tool_use || {};
        for (var useKey in previousUse) {
          if (Object.prototype.hasOwnProperty.call(previousUse, useKey)) bumpedTable[useKey] = previousUse[useKey];
        }
        bumpedTable[bumpedView] = (bumpedTable[bumpedView] || 0) + 1;
        data.get_settings.tool_use = bumpedTable;
        var bumpedRecent = (data.get_settings.tool_recent || []).filter(function (item) {
          return item !== bumpedView;
        });
        bumpedRecent.unshift(bumpedView);
        data.get_settings.tool_recent = bumpedRecent.slice(0, 32);
        return Promise.resolve(bumpedTable);
      }
      if (cmd === "set_quick_tools") {
        var requestedQuick = Array.isArray(payload && payload.views) ? payload.views : [];
        var nextQuick = [];
        requestedQuick.forEach(function (raw) {
          var view = String(raw || "").trim();
          if (!view || nextQuick.indexOf(view) >= 0) return;
          nextQuick.push(view);
        });
        nextQuick = nextQuick.slice(0, 3);
        data.get_settings.quick_tools = nextQuick;
        return Promise.resolve(nextQuick.slice());
      }
      if (cmd === "forget_recent_tool") {
        var forgottenView = String((payload && payload.view) || "");
        data.get_settings.tool_recent = (data.get_settings.tool_recent || []).filter(function (item) {
          return item !== forgottenView;
        });
        return Promise.resolve(data.get_settings.tool_recent.slice());
      }
      if (Object.prototype.hasOwnProperty.call(data, cmd)) return Promise.resolve(data[cmd]);
      return Promise.reject(new Error("mock: no data for " + cmd));
    },
  };

  function clickWhenReady(selector, done) {
    var tries = 0;
    var tick = setInterval(function () {
      tries += 1;
      var el = document.querySelector(selector);
      if (el) {
        el.click();
        window.__viewOpened = true;
        clearInterval(tick);
        if (done) done();
      } else if (tries > 60) {
        clearInterval(tick);
      }
    }, 100);
  }

  function pickAccent() {
    var btns = Array.prototype.slice.call(document.querySelectorAll("button"));
    return (
      btns.filter(function (b) {
        return /btn-accent/.test(b.className) && /确认清理|确认清空/.test(b.textContent || "");
      })[0] || btns.filter(function (b) { return /btn-accent/.test(b.className); }).pop()
    );
  }

  if (wantArm) {
    // armed 态要的是「主操作那一个」按钮：按文案挑，挑不到再退到最后一个 accent。
    var tries = 0;
    var tick = setInterval(function () {
      tries += 1;
      var hitBtn = pickAccent();
      if (hitBtn) {
        hitBtn.click();
        clearInterval(tick);
      } else if (tries > 40) {
        clearInterval(tick);
      }
    }, 100);
  }

  // 工具详情没有 URL 深链（view 是组件内部 state），只能点工具卡：
  // 卡片带 data-tool=<view>，比按中文标题匹配稳。
  if (wantView) {
    clickWhenReady('[data-tool="' + wantView + '"]', null);
  }

  // 流量监控的二级动作（切到 PCAP 文件 / 选文件 / 点开始）也是组件 state，
  // ?traffic=... 只在同时给了 ?view=traffic 时用；缺失驱动两态不需要点击。
  if (wantTraffic && wantTraffic !== "nodriver") {
    var trSteps = 0;
    var trDetailClicked = false;
    var trTick = setInterval(function () {
      trSteps += 1;
      if (trSteps > 90) {
        clearInterval(trTick);
        return;
      }
      var trIsFile = /^(file|file-picked|file-done|waiting-file|file-nodriver)$/.test(wantTraffic);
      if (trIsFile) {
        var trTabs = document.querySelectorAll(".tm-source");
        if (trTabs.length >= 2 && !trTabs[1].classList.contains("on")) {
          trTabs[1].click();
          return;
        }
      }
      var trFilePick = document.querySelector(".tm-filepick");
      if (
        /^(file-picked|file-done|waiting-file)$/.test(wantTraffic) &&
        trFilePick &&
        !document.querySelector(".tm-filedrop")
      ) {
        var trChoose = trFilePick.querySelector(".btn");
        if (trChoose && !trChoose.disabled) {
          trChoose.click();
          return;
        }
      }
      var trWaitCard = document.querySelector(".tm-wait-card");
      var trOverview = document.querySelector(".tm-ov");
      var trNotify = document.querySelector(".tm-notify-grid, .tm-notify-events");
      if (
        trOverview ||
        (trWaitCard && wantTrafficTab !== "connections" && wantTrafficTab !== "notifications") ||
        (wantTrafficTab === "notifications" && trNotify)
      ) {
        if (wantTrafficTab === "connections" && trOverview) {
          var connTabBtn = document.querySelector('[data-run-tab="connections"]');
          if (connTabBtn && !document.querySelector(".tm-table-card")) {
            connTabBtn.click();
            return;
          }
          if (!document.querySelector(".tm-table-card")) return;
          var trWantDetail = params.get("connDetail");
          var trDetailRoot = document.querySelector(".tm-detail, .tm-detail-loading, .tm-detail-error");
          if (!trDetailRoot && trWantDetail && !trDetailClicked) {
            var trRows = document.querySelectorAll(".tm-trow");
            var trRowIdx = Math.max(0, (parseInt(trWantDetail, 10) || 1) - 1);
            if (trRows[trRowIdx]) {
              trDetailClicked = true;
              trRows[trRowIdx].click();
              return;
            }
          }
          if (trDetailRoot) {
            if (!document.querySelector(".tm-detail")) {
              if (document.querySelector(".tm-detail-error")) {
                clearInterval(trTick);
              }
              return;
            }
            if (params.get("detailPing") === "1") {
              var trPingBox = document.querySelector(".tm-latency-box");
              if (trPingBox && trPingBox.getAttribute("data-ping-state") === "idle") {
                var trPingBtn = document.querySelector(".tm-detail-ping-btn");
                if (trPingBtn && !trPingBtn.disabled) {
                  trPingBtn.click();
                  return;
                }
              }
              if (trPingBox && trPingBox.getAttribute("data-ping-state") === "loading") return;
            }
            if (params.get("detailRaw") === "1" && !document.querySelector(".tm-detail-raw-pre")) {
              var trRawBtn = document.querySelector(".tm-detail-raw-btn");
              if (trRawBtn) {
                trRawBtn.click();
                return;
              }
            }
            if (params.get("detailCopy") === "1") {
              var trCopyBtn = document.querySelector(".tm-ep-copy");
              if (trCopyBtn && !trCopyBtn.classList.contains("on") && !trCopyBtn.dataset.mockCopied) {
                trCopyBtn.dataset.mockCopied = "1";
                trCopyBtn.click();
                return;
              }
              if (trCopyBtn && !trCopyBtn.classList.contains("on")) return;
            }
            if (params.get("detailExport") === "1") {
              var trDetailNote = document.querySelector(".tm-alerts .tm-conn-note");
              if (!trDetailNote) {
                var trExpBtn = document.querySelector(".tm-detail-export-wrap > button");
                var trExpMenu = document.querySelector(".tm-detail-export-wrap .tm-export-menu");
                if (!trExpMenu && trExpBtn && !trExpBtn.disabled) {
                  trExpBtn.click();
                  return;
                }
                var trExpItem = document.querySelector(".tm-detail-export-wrap .tm-export-item");
                if (trExpItem) {
                  trExpItem.click();
                  return;
                }
              }
            }
            clearInterval(trTick);
            return;
          }
          if (wantConnEmpty) {
            var connFinp = document.querySelector(".tm-finput");
            if (connFinp && !connFinp.value) {
              var connSetter = Object.getOwnPropertyDescriptor(
                window.HTMLInputElement.prototype,
                "value"
              ).set;
              connSetter.call(connFinp, "zzz-no-match");
              connFinp.dispatchEvent(new Event("input", { bubbles: true }));
              return;
            }
          }
          if (wantConnMenu) {
            var connExpBtn = document.querySelector(".tm-export-wrap button");
            if (connExpBtn && !document.querySelector(".tm-export-menu")) {
              connExpBtn.click();
              return;
            }
          }
          if (params.get("connSort") === "1") {
            var connSortBtn = document.querySelector(".tm-th-sort");
            if (connSortBtn && !connSortBtn.dataset.mockSorted) {
              connSortBtn.dataset.mockSorted = "1";
              connSortBtn.click();
              return;
            }
          }
          if (params.get("connPage") === "2") {
            var connPagerBtns = document.querySelectorAll(".tm-pager .tm-page-btn");
            var connNextBtn = connPagerBtns[connPagerBtns.length - 1];
            if (connNextBtn && !connNextBtn.disabled && !connNextBtn.dataset.mockPage) {
              connNextBtn.dataset.mockPage = "1";
              connNextBtn.click();
              return;
            }
          }
          if (params.get("connExport") === "1" && !document.querySelector(".tm-conn-note")) {
            var connExportBtn = document.querySelector(".tm-export-wrap button");
            var connExportMenu = document.querySelector(".tm-export-menu");
            if (!connExportMenu && connExportBtn && !connExportBtn.disabled) {
              connExportBtn.click();
              return;
            }
            var connExportItem = document.querySelector(".tm-export-item");
            if (connExportItem) {
              connExportItem.click();
              return;
            }
          }
        } else if (wantTrafficTab === "notifications" && trOverview) {
          var trNotifyTabBtn = document.querySelector('[data-run-tab="notifications"]');
          if (trNotifyTabBtn && !trNotify) {
            trNotifyTabBtn.click();
            return;
          }
        }
        if (wantTrafficTab === "notifications" && trNotify) {
          if (params.get("notifyExpand") === "1") {
            var trThrEv = document.querySelector('.tm-ev[data-ev-kind="threshold"]');
            if (trThrEv && !trThrEv.querySelector(".tm-exp-panel")) {
              var trThrHit = trThrEv.querySelector(".tm-ev-hit");
              if (trThrHit) {
                trThrHit.click();
                return;
              }
            }
            if (trThrEv && !trThrEv.querySelector(".tm-exp-panel")) return;
          }
          if (params.get("notifyMarkAll") === "1") {
            var trMarkBtn = document.querySelector("[data-notify-markall]");
            if (trMarkBtn && !trMarkBtn.disabled && !trMarkBtn.dataset.mockClicked) {
              trMarkBtn.dataset.mockClicked = "1";
              trMarkBtn.click();
              return;
            }
            if (trMarkBtn && !trMarkBtn.disabled && trMarkBtn.dataset.mockClicked) return;
          }
          if (params.get("notifyConfirm") === "1") {
            if (!document.querySelector(".tm-confirm")) {
              var trClearBtn = document.querySelector("[data-notify-clear]");
              if (trClearBtn && !trClearBtn.disabled) {
                trClearBtn.click();
                return;
              }
            }
            clearInterval(trTick);
            return;
          }
          var trWantSettings =
            params.get("settingsModal") === "1" ||
            params.get("settingsViaNotify") === "1" ||
            !!params.get("settingsTab") ||
            params.get("settingsBrowse") === "1" ||
            params.get("settingsClear") === "1" ||
            params.get("settingsApply") === "1" ||
            params.get("settingsToggle");
          if (trWantSettings) {
            var trSettingsModal = document.querySelector(".tm-settings-modal");
            if (!trSettingsModal) {
              var trGear = document.querySelector("[data-run-settings]");
              var trSideSet = document.querySelector(
                "[data-notify-settings], [data-notify-open-settings]"
              );
              var trSetTrigger =
                params.get("settingsViaNotify") === "1" && trSideSet ? trSideSet : trGear;
              if (trSetTrigger && !trSetTrigger.disabled) {
                trSetTrigger.click();
                return;
              }
              return;
            }
            var trTabWant = params.get("settingsTab");
            if (trTabWant) {
              var trTabOn = document.querySelector(".tm-settings-tab.on");
              if (trTabOn && trTabOn.getAttribute("data-settings-tab") !== trTabWant) {
                var trTabBtn = document.querySelector(
                  '[data-settings-tab="' + trTabWant + '"]'
                );
                if (trTabBtn) {
                  trTabBtn.click();
                  return;
                }
              }
              if (!trTabOn) return;
            }
            if (params.get("settingsToggle")) {
              var trToggleWant = params.get("settingsToggle");
              var trToggleScope = document.querySelector(".tm-settings-modal") || document;
              var trToggleBtn = trToggleScope.querySelector(
                '[data-set-toggle="' + trToggleWant + '"]'
              );
              if (trToggleBtn && !trToggleBtn.disabled) {
                if (!trToggleBtn.dataset.mockClicked) {
                  trToggleBtn.dataset.mockClicked = "1";
                  trToggleBtn.dataset.mockBefore =
                    trToggleBtn.getAttribute("aria-checked") || "";
                  trToggleBtn.click();
                  return;
                }
                if (
                  (trToggleBtn.getAttribute("aria-checked") || "") ===
                  trToggleBtn.dataset.mockBefore
                ) {
                  return;
                }
              } else if (trToggleBtn) {
                return;
              }
            }
            if (params.get("settingsBrowse") === "1") {
              var trBrowseBtn = document.querySelector('[data-general-browse="country"]');
              var trCountryInput = document.querySelector('[data-general-path="country"]');
              if (
                trBrowseBtn &&
                trCountryInput &&
                trCountryInput.value.indexOf("GeoLite2-Country") === -1
              ) {
                if (!trBrowseBtn.disabled) {
                  trBrowseBtn.click();
                  return;
                }
                if (!trBrowseBtn.disabled) return;
              }
              if (
                trCountryInput &&
                trCountryInput.value.indexOf("GeoLite2-Country") === -1
              ) {
                return;
              }
            }
            if (params.get("settingsClear") === "1") {
              var trFieldClear = document.querySelector('[data-general-clear="country"]');
              if (trFieldClear && !trFieldClear.disabled) {
                trFieldClear.click();
                return;
              }
              if (trFieldClear && document.querySelector('[data-general-path="country"]').value) {
                return;
              }
            }
            if (params.get("settingsApply") === "1") {
              var trApplyBtn = document.querySelector("[data-settings-apply]");
              if (trApplyBtn) {
                if (!trApplyBtn.disabled && !trApplyBtn.dataset.mockClicked) {
                  trApplyBtn.dataset.mockClicked = "1";
                  trApplyBtn.click();
                  return;
                }
                if (
                  trApplyBtn.dataset.mockClicked &&
                  !document.querySelector(".tm-settings-applied")
                ) {
                  return;
                }
              }
            }
          }
          clearInterval(trTick);
          return;
        }
        clearInterval(trTick);
        return;
      }
      if (
        /^(waiting|running|running-paused|waiting-file|file-done)$/.test(wantTraffic)
      ) {
        var trStart = document.querySelector(".tm-info-foot .btn-accent");
        if (trStart && !trStart.disabled) trStart.click();
      }
    }, 150);
  }

  // 工具页内部还有第二级页签（网络页 连接/探测/端口）：同样是组件 state，只能点。
  // 单独记 __tabOpened，别借用 __viewOpened——两级都要各自自证，不然「点了没开」
  // 会被上一级的 hit 掩盖成一条 PASS。
  if (wantTab) {
    var tabTries = 0;
    var tabTick = setInterval(function () {
      tabTries += 1;
      var el = document.querySelector('[data-net-tab="' + wantTab + '"]');
      if (el) {
        el.click();
        window.__tabOpened = true;
        clearInterval(tabTick);
      } else if (tabTries > 80) {
        clearInterval(tabTick);
      }
    }, 100);
  }

  // 「按开机耗时」排序是组件 state，没有深链：?order=cost 就替用户点那一下。
  // 与上面两级页签同理，点了有没有生效单独记 __startOrdered。
  if (params.get("order") === "cost") {
    var ordTries = 0;
    var ordTick = setInterval(function () {
      ordTries += 1;
      var chips = document.querySelectorAll("[data-start-order] .chip");
      if (chips.length >= 2) {
        chips[1].click();
        window.__startOrdered = true;
        clearInterval(ordTick);
      } else if (ordTries > 80) {
        clearInterval(ordTick);
      }
    }, 100);
  }

  // 进程页的二级页签（进程 / 服务）也是组件 state：?ptab=service 替用户点一下，
  // 服务的行内开关与回执只有切到这一页才存在。
  if (params.get("ptab")) {
    var ptabWant = params.get("ptab");
    var ptabTries = 0;
    var ptabTick = setInterval(function () {
      ptabTries += 1;
      var el = document.querySelector('[data-proc-tab="' + ptabWant + '"]');
      if (el) {
        el.click();
        window.__procTabOpened = ptabWant;
        clearInterval(ptabTick);
      } else if (ptabTries > 120) {
        clearInterval(ptabTick);
      }
    }, 100);
  }

  // 行内开关也没有深链：?toggle=1|task|service 替用户点第一行那个开关，
  // 拍回执与「撤销」——三类来源用同一套取证手脚。
  if (params.get("toggle")) {
    var toggleKind = params.get("toggle");
    var toggleSel =
      toggleKind === "task"
        ? "[data-task-toggle]:not([disabled])"
        : toggleKind === "service"
          ? "[data-svc-start-toggle]:not([disabled])"
          : "[data-start-toggle]:not([disabled])";
    var togTries = 0;
    var togTick = setInterval(function () {
      togTries += 1;
      var el = document.querySelector(toggleSel);
      if (el) {
        el.click();
        window.__startToggled = toggleKind;
        clearInterval(togTick);
      } else if (togTries > 100) {
        clearInterval(togTick);
      }
    }, 100);
  }

  // 处置回执的摊开态也没有深链：?deeds=open[&deedkind=task|service] 替用户
  // 点一下那一类回执卡上的「逐条看」。
  if (params.get("deeds") === "open") {
    var deedKind = params.get("deedkind") || "startup";
    var deedTries = 0;
    var deedTick = setInterval(function () {
      deedTries += 1;
      var el = document.querySelector('[data-deed-card="' + deedKind + '"] [data-deed-toggle]');
      if (el) {
        el.click();
        window.__deedsOpened = deedKind;
        clearInterval(deedTick);
      } else if (deedTries > 120) {
        clearInterval(deedTick);
      }
    }, 100);
  }

  // 候选清单没有深链：?cands=1 替用户点开那一条「可能是这几条」，摊开后截同一页。
  if (params.get("cands") === "1") {
    var candTries = 0;
    var candTick = setInterval(function () {
      candTries += 1;
      var el = document.querySelector("[data-health-candidates]");
      if (el) {
        el.click();
        window.__candsOpened = true; // 自证：没点开就别让截图冒充摊开态
        clearInterval(candTick);
      } else if (candTries > 120) {
        clearInterval(candTick);
      }
    }, 100);
  }

  // 慢应用行在首屏之下：?to=boot 替用户把那一行滚到屏幕中间，
  // 否则一屏截图只有结论、拍不到行上的徽标与候选。配合 ?cands=1 时等摊开再滚。
  if (params.get("to") === "boot") {
    var bootTries = 0;
    var bootTick = setInterval(function () {
      bootTries += 1;
      var rows = document.querySelectorAll("[data-health-slow-row]");
      var needCands = params.get("cands") === "1";
      if (rows.length && (!needCands || window.__candsOpened)) {
        var target = rows[0];
        // 窄窗里摊开的候选会落到折叠线以下：这时改滚候选面板本身，别只滚到行首
        // （滚到行首的话，一屏只露出候选的前两行，图上分不清是摊开了还是被截断了）。
        if (needCands && window.innerHeight < 900) {
          var firstCand = document.querySelector("[data-health-candidate]");
          if (firstCand && firstCand.parentElement) target = firstCand.parentElement;
        }
        target.scrollIntoView({ block: "center" });
        window.__scrolledToBoot = true;
        clearInterval(bootTick);
      } else if (bootTries > 120) {
        clearInterval(bootTick);
      }
    }, 100);
  }

  // 体检页 → 启动项页的直达：?fromhealth=1 时点第一条「在启动项里看」。
  // 走的是真实跳转（navigate + state），跳完 URL 变成 /tools，截图就是启动项页。
  if (params.get("fromhealth") === "1") {
    var fhTries = 0;
    var fhTick = setInterval(function () {
      fhTries += 1;
      var el = document.querySelector("[data-health-startup]");
      if (el) {
        el.click();
        window.__healthJumped = true;
        clearInterval(fhTick);
      } else if (fhTries > 120) {
        clearInterval(fhTick);
      }
    }, 100);
  }

  // 体检页 → 计划任务 / 服务页的直达：?fromhealth-task=1 / ?fromhealth-service=1
  // 点对应的出口，跳的是真实 navigate，跳完截图就是目标页的定位态。
  ["task", "service"].forEach(function (kind) {
    if (params.get("fromhealth-" + kind) !== "1") return;
    var tries = 0;
    var tick = setInterval(function () {
      tries += 1;
      var el = document.querySelector("[data-health-" + kind + "]");
      if (el) {
        el.click();
        window.__healthJumped = kind;
        clearInterval(tick);
      } else if (tries > 120) {
        clearInterval(tick);
      }
    }, 100);
  });

  // 「清理进行中」整块没有深链，只能按真实用户路径点出来：  // 先点「临时文件」卡（进度大头在它身上），再点主按钮，再点两段式确认的第二段。
  function findByText(selector, text) {
    var list = Array.prototype.slice.call(document.querySelectorAll(selector));
    return (
      list.filter(function (el) {
        return (el.textContent || "").indexOf(text) >= 0;
      })[0] || null
    );
  }

  if (wantCleanup) {
    var cleanupSteps = [
      function () { return findByText("button.card", "临时文件"); },
      function () { return findByText("button", "一键清理"); },
      function () { return findByText("button", "确认清理"); },
    ];
    var csIndex = 0;
    var csTries = 0;
    var csTick = setInterval(function () {
      csTries += 1;
      var el = cleanupSteps[csIndex] ? cleanupSteps[csIndex]() : null;
      if (el) {
        el.click();
        window.__cleanupStep = csIndex + 1; // 自证：点到第几步，别让「没点开」被当成 PASS
        csIndex += 1;
        csTries = 0;
        if (csIndex >= cleanupSteps.length) clearInterval(csTick);
      } else if (csTries > 60) {
        clearInterval(csTick);
      }
    }, 150);
  }

  if (wantLong && !wantView) {
    // 只污染「像名字的」文本：读数（23.7 GB · 104761 项、已索引 986415 项）一律跳过。
    // 否则量到的全是「把读数字段拉长」这种真机上不存在的越界，白红一片还指错对象。
    // 工具详情视图用数据级长字段（见上），不再叠一层 DOM 注入。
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

  // 常用工具栏造态：?quickMenu=recent|pinned 右键打开对应第一枚工具的菜单；
  // ?quickMenuAction=<data-quick-action> 再点一次菜单项；?quickPicker=1 打开自定义选择器；
  // ?quickPick=<view> 在选择器里点一次该工具。全部走真实 DOM 事件，不另造界面状态。
  if (params.get("quickMenu") || params.get("quickPicker") === "1") {
    var quickTries = 0;
    var quickTick = setInterval(function () {
      quickTries += 1;
      var quickSection = (params.get("quickMenu") || "").trim();
      if (quickSection) {
        var quickTarget = document.querySelector('[data-quick-section="' + quickSection + '"]');
        if (quickTarget) {
          if (!document.querySelector("[data-quick-menu]")) {
            var qr = quickTarget.getBoundingClientRect();
            quickTarget.dispatchEvent(
              new MouseEvent("contextmenu", {
                bubbles: true,
                cancelable: true,
                clientX: Math.round(qr.left + qr.width / 2),
                clientY: Math.round(qr.top + qr.height / 2),
              })
            );
            return;
          }
          var quickAction = (params.get("quickMenuAction") || "").trim();
          if (quickAction) {
            var actionBtn = document.querySelector(
              '[data-quick-menu] [data-quick-action="' + quickAction + '"]'
            );
            if (actionBtn && !actionBtn.disabled) {
              actionBtn.click();
              clearInterval(quickTick);
            }
          }
          return;
        }
      } else if (params.get("quickPicker") === "1") {
        var quickAdd = document.querySelector("[data-quick-add]");
        if (quickAdd) {
          if (!document.querySelector("[data-quick-picker]")) {
            quickAdd.click();
            return;
          }
          var quickPickView = (params.get("quickPick") || "").trim();
          if (quickPickView) {
            var quickPickBtn = document.querySelector(
              '[data-quick-pick="' + quickPickView + '"]'
            );
            if (quickPickBtn && !quickPickBtn.disabled) {
              quickPickBtn.click();
              clearInterval(quickTick);
            }
          }
          return;
        }
      }
      if (quickTries > 80) clearInterval(quickTick);
    }, 80);
  }

  if (wantQuickLong) {
    setTimeout(function () {
      var quickLeaves = document.querySelectorAll("[data-dashboard-quick-tools] span");
      Array.prototype.forEach.call(quickLeaves, function (el) {
        if (el.children.length) return;
        var quickText = (el.textContent || "").trim();
        if (!quickText || quickText.length < 2) return;
        el.textContent =
          quickText + " · " + quickText + "（长名称）· C:\\ProgramData\\VeryLongCompanyName\\nested\\" + quickText;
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
      var clipOk = 0;
      // 被祖先正常裁掉的内容不算溢出：`truncate` 容器（overflow hidden + ellipsis）里那段
      // 超长文本，rect 会越过卡片边界，但用户看到的是省略号，不是跑出去的字。
      // 只豁免「裁切祖先自己没越界」的情况——祖孙一起越界，那是真溢出，还要报。
      function clippedByAncestor(node, limitRight) {
        var nr = node.getBoundingClientRect();
        var p = node.parentElement;
        while (p && p !== document.body) {
          var pcs = getComputedStyle(p);
          if (pcs.overflowX !== "visible" || pcs.overflowY !== "visible") {
            var pr = p.getBoundingClientRect();
            return pr.right <= limitRight + 1 && pr.left <= nr.left + 1;
          }
          p = p.parentElement;
        }
        return false;
      }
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
            if (clippedByAncestor(el, cr.right)) clipOk += 1;
            else outOfCard.push(el.tagName.toLowerCase() + '"' + label + '"+' + Math.round(r.right - cr.right));
          }
        }
        if (label && r.right > vw + 1 && r.width > 2) {
          if (clippedByAncestor(el, vw)) clipOk += 1;
          else offView.push(el.tagName.toLowerCase() + '"' + label + '"+' + Math.round(r.right - vw));
        }
      });

      parts.push("CLIPPED=" + (clipped.slice(0, 6).join(" ") || "none"));
      parts.push("HARDCLIP=" + (hardClip.slice(0, 6).join(" ") || "none"));
      parts.push("OUTCARD=" + (outOfCard.slice(0, 6).join(" ") || "none"));
      parts.push("OFFVIEW=" + (offView.slice(0, 6).join(" ") || "none"));
      // 豁免了多少条也要写出来：豁免不读数，等于给探针开了个无声后门。
      parts.push("CLIPOK=" + clipOk);
      // 自证位：深链到底点开没点开、长字段到底进没进 DOM。
      // 没有这两个读数，「视图没打开」会被当成「布局没问题」，PASS 全是假的。
      if (wantView) {
        parts.push("VIEW=" + wantView + "/" + (window.__viewOpened ? "hit" : "miss"));
      }
      if (wantTab) {
        parts.push("TAB=" + wantTab + "/" + (window.__tabOpened ? "hit" : "miss"));
      }
      if (wantLong) {
        var bodyText = document.body.innerText || "";
        var marks = [];
        if (bodyText.indexOf("Quarterly-Business-Review") >= 0) marks.push("file");
        if (bodyText.indexOf("very-long-service-endpoint") >= 0) marks.push("host");
        if (bodyText.indexOf("每周日深夜对系统盘") >= 0) marks.push("plan");
        if (bodyText.indexOf("VeryLongNestedFolderName") >= 0) marks.push("path");
        // DOM 注入路子（网格类页面）没有固定长串，用注入标记自证。
        if (bodyText.indexOf("（长名称）") >= 0) marks.push("dom");
        parts.push("LONG=" + (marks.join("+") || "miss"));
      }
      if (wantQuickLong) {
        var quickRow = document.querySelector("[data-dashboard-quick-tools]");
        var quickHit = quickRow && (quickRow.textContent || "").indexOf("（长名称）") >= 0;
        parts.push("QUICKLONG=" + (quickHit ? "hit" : "miss"));
      }
      // 「首屏容下整张账卡」得用读数证明，不靠肉眼：卡片下沿 vs 可视高。
      // 只看账卡自己，不拿整页 scrollHeight 兜——页面别处超长不该替账卡背锅。
      var ledgerCard = document.querySelector("[data-cleanup-ledger]");
      if (ledgerCard) {
        var lr = ledgerCard.getBoundingClientRect();
        parts.push("LEDGERFIT=" + Math.round(lr.bottom) + "/" + document.documentElement.clientHeight);
      }
      document.body.setAttribute("data-geom", parts.join("|"));
    }, 2600);
  }
})();
