# W0 取证：温度与风扇到底能读到几条（MS-7B18 / 2026-12-26）

问的问题只有一个：**不装内核驱动 vs 装内核驱动，这台机器上分别能读到几条温度、几条风扇转速。**
这张表决定「温度与风扇监控」值不值得做、以及值不值得背上驱动的包袱。

## 方法

- 无驱动：直接查 Windows 自带数据源（WMI / 性能计数器 / ADL），见下「无驱动」列。
- 有驱动：LibreHardwareMonitor v0.9.6 便携版（`LibreHardwareMonitor.NET.10.zip`，MPL-2.0），
  引用其 `LibreHardwareMonitorLib.dll` 写了一个一次性转储程序（`SensorDump`，跑完即删），
  提权运行，把 `Computer.Hardware` 全树（含 SubHardware）的 `SensorType / Name / Value` 落成 TSV。
- 机器：MSI MAG Z390 TOMAHAWK（MS-7B18）/ i9-9900K / RX 5700 XT / 驱动 32.0.21045。

## 读数对照

| 数据源 | 无驱动 | 有驱动（LHM 0.9.6，管理员） |
| --- | --- | --- |
| CPU 每核温度 | 无 | **8 核 56–64 °C**，Core Max 64、Core Average 59.25、CPU Package 62、每核 Distance to TjMax |
| 主板温度 | 仅 ACPI 一个热区（`\_TZ.TZ00` 27.9 °C） | CPU Core 63.5、Temp#1 66.5、Temp#2 36、Temp#3/#4 14、Temp#5 51（Nuvoton NCT6797D） |
| 机箱/CPU 风扇转速 | `Win32_Fan` 3 条全空 | **Fan#1 890 / #2 612 / #3 0 / #4 0 / #5 476 / #6 670 / #7 0**（RPM，7 通道） |
| 风扇 PWM 占空 | 无 | Fan#1 35.7%、#3 57.6% 等（Control 类） |
| GPU 温度 | 无（`ADL2_Overdrive5/6/N` 分别 -1 / -8 / -8） | GPU Core 44、Memory 48、VR VDDC 36、Hot Spot 44 |
| GPU 风扇转速 | 无 | **GPU Fan 690 RPM** |
| 硬盘温度 | 无 | NVMe 39 / 46，SATA SSD 28 / 26，HDD 40 |
| 电压 / 频率 / 负载 / 功耗 | 无 | 26 / 12 / 56 / 5 条 |

合计：有驱动时 279 条读数，其中 **温度 43 条、风扇转速 8 条**；无驱动时 **温度 1 条、风扇 0 条**。

## 结论

1. **这个功能只有一条可行入口：内核级驱动。** 无驱动做出来的只会是一格 ACPI 温度的空壳。
2. **AMD 的 ADL Overdrive 接口在新驱动上已整体废弃**（OD5 = -1，OD6/ODN = -8 NOT_SUPPORTED），
   而 LHM 在同一台机器上能读到 GPU 温度与 690 RPM，说明它走的是另一条内部路径。
   所以「自己调 ADL」不是省事的做法，反而更贵。
3. 驱动代价是实打实的：**必须管理员**、要加载内核驱动、每个大版本要跟进。换来的是 43 条温度 + 8 条转速。

## 实现路线（待定，二选一）

| 方案 | 做法 | 代价 | 保真度 |
| --- | --- | --- | --- |
| A. sidecar（推荐做首版） | 随包分发 `LibreHardwareMonitorLib`（MPL-2.0，保留版权声明与源码获取方式），做成一个只吐 JSON 的 .NET 小进程，Dockio（Rust）拉起它读一次 | 多一个进程、多一份 .NET 运行时（约 9 MB）、需管理员启动 | 与 LHM 完全一致 |
| B. Rust 自研 | 移植 LHM 的 SuperIO 芯片表与读法，自己接 PawnIO（GPL-2.0）做内核访问 | 工作量大数倍，驱动签名与 AV 白名单要自己扛 | 取决于移植覆盖度 |

界面一律我们自己做，不沿用 LHM 的 WinForms 树。

## sidecar 首版实测（2026-12-26，方案 A）

源码 `sidecar/sensors/`（`Dockio.Sensors`，net10.0-windows，`PackageReference LibreHardwareMonitorLib 0.9.6`），
只读一次、吐 JSON、退出。

| 发布方式 | 体积 | 结果 |
| --- | --- | --- |
| 自包含单文件（不裁剪） | **76,977,466 B（73.4 MiB）** | ✅ 提权跑通：278 条读数、温度 43、风扇 8 |
| 自包含单文件 + `PublishTrimmed` | 16,485,800 B（15.7 MiB） | ❌ 崩（`0xE0434352`，JSON 序列化被裁），无输出 |
| 自包含单文件 + `TrimMode=partial` | 16,485,800 B（同上，未生效） | ❌ 同样崩 |

问题：**73.4 MiB 对一个 3.2 MiB 的安装包来说不可接受**（体积放大 23 倍）。
把裁剪修好有明确路子：JSON 改 `JsonSerializerContext` 源生成 + 对 `LibreHardwareMonitorLib` 加
`TrimmerRootAssembly`（保整库），预计 16–20 MiB 且传感器不丢。这条路要在批 W 内验证到位。
若最终仍不可接受，唯一干净的出路是方案 B（Rust 自研 SuperIO + PawnIO），不是「框架依赖 + 让用户装 .NET 运行时」。

## 已知坑（写进台账）

- `LibreHardwareMonitor.zip` 是 .NET Framework 版，在 .NET 10 宿主里会在
  `Mutex(Boolean, String, Boolean ByRef, MutexSecurity)` 上报 `MissingMethodException`；
  .NET 10 宿主必须下 `LibreHardwareMonitor.NET.10.zip`。
- 引用不在 `deps.json` 里的程序集（LHM 便携版解包目录提供的那种），
  `AssemblyResolve` 必须注册在 `[ModuleInitializer]` 里；写在 `Main` 开头会先炸，
  因为 JIT 编译 `Main` 时就要解析 `Computer` 类型。
