// Dockio 传感器服务（批 X）。
//
// 为什么是 Windows 服务而不是「App 拉起的提权子进程」：
//   · 风扇控制要在界面关掉、用户注销后继续按策略跑；
//   · 提权面只开一次（装服务时），之后界面任何操作都不再弹 UAC；
//   · 服务由 SCM 托管，开机自启、崩溃重启、被 Stop 时有明确的收尾时机——
//     收尾就是把所有通道 SetDefault() 交回 BIOS，这比「子进程被父进程带走」可靠。
//
// 通信：命名管道 `\\.\pipe\dockio-sensors`，行协议与 `--serve` 完全一致（同一个 HandleRequest）。
// 管道 ACL 显式放行 Authenticated Users 读写：服务跑在 LocalSystem，不显式放行的话普通用户连不上。
//
// 安装/卸载需要管理员：`--install-service` / `--uninstall-service`（由 Dockio 用 runas 调一次）。
// 服务本体反向依赖 APP：服务不认识界面，界面不在也能按最后一份策略跑。

using System.Diagnostics;
using System.IO.Pipes;
using System.Security.AccessControl;
using System.Security.Principal;
using System.ServiceProcess;
using System.Text;

namespace Dockio.Sensors;

internal sealed class SensorsService : ServiceBase
{
    internal const string ServiceId = "Dockio.Sensors";
    internal const string PipeName = "dockio-sensors";

    private static readonly UTF8Encoding Utf8NoBom = new(false);

    private Thread _pipeThread;
    private volatile bool _stopping;
    private string _openError;

    // 安全闭环的四个常数：界面预览回执里读的是同一组数，改一处即可。
    internal const int HeartbeatTimeoutSec = 90;
    internal const int GuardTimeoutSec = 120;
    internal const double CpuLimitC = 85;
    internal const double GpuLimitC = 90;
    internal const double BoardLimitC = 80;

    private static DateTime _lastTouchUtc = DateTime.UtcNow;
    private static volatile bool _softwareControl;
    private static volatile bool _protection;
    private static Process _guard;
    private static string _guardHb;
    private Thread _watchdog;

    public SensorsService()
    {
        ServiceName = ServiceId;
        CanStop = true;
        CanShutdown = true;
        AutoLog = false;
    }

    protected override void OnStart(string[] args)
    {
        Log("start");
        if (!Program.OpenForService(out _openError))
        {
            // 驱动打不开不算致命：服务照常在线，把原因如实回给界面（不假装有通道）。
            Log("open_failed " + _openError);
        }

        _pipeThread = new Thread(PipeLoop) { IsBackground = true, Name = "dockio-sensors-pipe" };
        _pipeThread.Start();

        // 方案跟着服务走：服务起来就自己读盘，不依赖界面先跑一次。
        FanProfiles.Load();
        Log("profiles_loaded " + (FanProfiles.List()["profiles"] as System.Text.Json.Nodes.JsonArray)?.Count);

        _watchdog = new Thread(WatchdogLoop) { IsBackground = true, Name = "dockio-sensors-watchdog" };
        _watchdog.Start();
    }

    /// <summary>界面每 ping 一次就摸一下心跳——看门狗据此区分「有人在看」和「界面没了」。</summary>
    internal static void Touch() => _lastTouchUtc = DateTime.UtcNow;

    /// <summary>一进软件控制就上双保险：服务内看门狗盯界面心跳，进程外守卫盯本服务死活。</summary>
    internal static void OnSoftwareControl()
    {
        _lastTouchUtc = DateTime.UtcNow;
        _softwareControl = true;
        ArmGuard();
    }

    /// <summary>全部交回 BIOS：撤掉软件控制标记，守卫也随之收摊（删心跳文件即退出）。</summary>
    internal static void OnReleased()
    {
        _softwareControl = false;
        DisarmGuard();
    }

    private static string GuardDir =>
        Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData), "Dockio");

    private static void ArmGuard()
    {
        try
        {
            Directory.CreateDirectory(GuardDir);
            _guardHb ??= Path.Combine(GuardDir, "fan-guard.hb");
            File.WriteAllText(_guardHb, DateTime.UtcNow.ToString("O"));

            if (_guard is { HasExited: false })
            {
                return;
            }

            var exe = Environment.ProcessPath;
            if (exe is null)
            {
                Log("arm_no_exe");
                return;
            }

            // 守卫是本服务的子进程（同样是提权身份），服务被强杀它也活着，才叫进程外回滚。
            _guard = Process.Start(new ProcessStartInfo
            {
                FileName = exe,
                Arguments = "--rollback-guard --hb \"" + _guardHb + "\" --timeout " + GuardTimeoutSec,
                UseShellExecute = false,
                CreateNoWindow = true,
            });
            Log("armed guard pid=" + (_guard?.Id.ToString() ?? "?"));
        }
        catch (Exception ex)
        {
            Log("arm_failed " + ex.GetType().Name + ": " + ex.Message);
        }
    }

    private static void DisarmGuard()
    {
        try
        {
            if (_guardHb is not null && File.Exists(_guardHb))
            {
                // 删心跳文件就是给守卫的「正常收摊」信号，它会自己退出，不必强杀。
                File.Delete(_guardHb);
            }

            if (_guard is { HasExited: false })
            {
                _guard.WaitForExit(1500);
            }

            if (_guard is { HasExited: false })
            {
                try { _guard.Kill(); } catch { }
            }

            _guard = null;
        }
        catch (Exception ex)
        {
            Log("disarm_failed " + ex.GetType().Name);
        }
    }

    private void WatchdogLoop()
    {
        while (!_stopping)
        {
            Thread.Sleep(2000);
            if (_stopping)
            {
                break;
            }

            // 曲线自己就是控制者：它不需要界面在场，也不看 _softwareControl——
            // 否则「没有界面手动接管」时曲线永远不启动，等于曲线只在上一次手动后才生效。
            var curvesOn = FanProfiles.HasEnabled;
            if (!_softwareControl && !curvesOn)
            {
                continue;
            }

            // 越温保护优先于一切：还归我们管的风扇直接推满，且不让它被心跳超时收走。
            if (Program.OverTemp(out var source, out var peak))
            {
                if (!_protection)
                {
                    var forced = Program.ForceFull();
                    _protection = true;
                    Log("watchdog_overtemp " + source + "=" + peak + "C forced=" + forced);
                }

                continue;
            }

            if (_protection)
            {
                // 温度回落就解除保护，并把控制权交回：接下来该由曲线（或用户）接手。
                Log("watchdog_overtemp_cleared");
                _protection = false;
                Program.ReleaseAllForService();
                OnReleased();
            }

            if (curvesOn)
            {
                try
                {
                    FanProfiles.Tick();
                }
                catch (Exception ex)
                {
                    Log("curve_tick_failed " + ex.GetType().Name + ": " + ex.Message);
                }
            }

            if (!_softwareControl)
            {
                continue;
            }

            // 心跳文件每 2s 摸一次：守卫据它判断本进程还活着。
            try
            {
                if (_guardHb is not null)
                {
                    File.WriteAllText(_guardHb, DateTime.UtcNow.ToString("O"));
                }
            }
            catch { }

            // 心跳超时只收「界面手动开的那份控制」：曲线在跑时主人是曲线，不是界面。
            var idle = (DateTime.UtcNow - _lastTouchUtc).TotalSeconds;
            if (idle > HeartbeatTimeoutSec && !FanProfiles.HasEnabled)
            {
                Log("watchdog_heartbeat_timeout idle=" + Math.Round(idle, 1));
                Program.ReleaseAllForService();
                OnReleased();
            }
        }
    }

    protected override void OnStop()
    {
        Log("stop");
        Shutdown();
    }

    protected override void OnShutdown()
    {
        Log("shutdown");
        Shutdown();
    }

    private void Shutdown()
    {
        _stopping = true;
        // 先交回 BIOS，再关设备：顺序反了就会把风扇留在软件占位上。
        Program.ReleaseAllForService();
        DisarmGuard();
        Program.CloseForService();
        Log("released");
    }

    private void PipeLoop()
    {
        while (!_stopping)
        {
            NamedPipeServerStream server = null;
            try
            {
                server = CreatePipe();
                server.WaitForConnection();

                // 接上一条就交给它自己的线程，主循环马上去等下一个连接。
                // 否则界面里两张卡同时问一次（风扇 + 曲线）就会撞上 ERROR_PIPE_BUSY 231，
                // 表现成「服务在跑，但卡片说连不上」。
                var conn = server;
                server = null;
                new Thread(() => ServeConnection(conn)) { IsBackground = true, Name = "dockio-sensors-conn" }.Start();
            }
            catch (IOException)
            {
                // 客户端正常断开（界面关掉、请求完就走）：不是错误，不记日志、不睡。
                if (_stopping)
                {
                    break;
                }
            }
            catch (Exception ex)
            {
                Log("pipe_error " + ex.GetType().Name + ": " + ex.Message);
                Thread.Sleep(500);
            }
            finally
            {
                server?.Dispose();
            }
        }
    }

    private void ServeConnection(NamedPipeServerStream server)
    {
        try
        {
            using var pipe = server;
            using var reader = new StreamReader(pipe, Utf8NoBom);
            using var writer = new StreamWriter(pipe, Utf8NoBom) { AutoFlush = true };

            string line;
            while (!_stopping && (line = reader.ReadLine()) is not null)
            {
                var reply = Reply(line, out var quit);
                if (reply is not null)
                {
                    writer.WriteLine(reply);
                }

                if (quit)
                {
                    break;
                }
            }
        }
        catch (IOException)
        {
            // 客户端先走一步：同 PipeLoop，不算错误。
        }
        catch (Exception ex)
        {
            Log("pipe_conn_error " + ex.GetType().Name + ": " + ex.Message);
        }
    }

    private string Reply(string line, out bool quit)
    {
        quit = false;
        if (_openError is not null)
        {
            // 设备没打开：只有 ping 能答，其它一律给原因，不编数据。
            var isPing = line.Contains("\"ping\"", StringComparison.Ordinal);
            if (!isPing)
            {
                return "{\"ok\":false,\"reason\":\"service_device_closed:" + Escape(_openError) + "\"}";
            }

            return "{\"ok\":true,\"pong\":true,\"elevated\":true,\"service\":true,\"pid\":" +
                   Environment.ProcessId + ",\"device\":false}";
        }

        return Program.HandleRequest(line, out quit);
    }

    private static string Escape(string s) => s.Replace("\\", "\\\\").Replace("\"", "\\\"");

    private static NamedPipeServerStream CreatePipe()
    {
        var security = new PipeSecurity();
        // 服务跑 LocalSystem：不显式放行，普通用户的界面连不上。
        security.AddAccessRule(new PipeAccessRule(
            new SecurityIdentifier(WellKnownSidType.AuthenticatedUserSid, null),
            PipeAccessRights.ReadWrite, AccessControlType.Allow));
        security.AddAccessRule(new PipeAccessRule(
            new SecurityIdentifier(WellKnownSidType.LocalSystemSid, null),
            PipeAccessRights.FullControl, AccessControlType.Allow));

        return NamedPipeServerStreamAcl.Create(
            PipeName,
            PipeDirection.InOut,
            NamedPipeServerStream.MaxAllowedServerInstances,
            PipeTransmissionMode.Byte,
            PipeOptions.None,
            0,
            0,
            security);
    }

    internal static void Log(string message)
    {
        try
        {
            var dir = Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData), "Dockio");
            Directory.CreateDirectory(dir);
            File.AppendAllText(
                Path.Combine(dir, "sensors-service.log"),
                DateTimeOffset.Now.ToString("O") + " " + message + Environment.NewLine,
                Utf8NoBom);
        }
        catch
        {
            // 日志写不了不影响服务本身。
        }
    }

    // ---------- 安装 / 卸载（需要管理员，由 App 用 runas 调一次）----------

    internal static string InstallJson()
    {
        var exe = Environment.ProcessPath;
        if (exe is null)
        {
            return "{\"ok\":false,\"reason\":\"no_process_path\"}";
        }

        // sc 要的是「一个 token」：路径带空格时必须把内层引号转义着塞进 binPath，
        // 否则 sc 把 --service 当成 create 的另一个参数，直接 1639（命令行无效）。
        var binPath = "\\\"" + exe + "\\\" --service";
        var steps = new (string args, int expect)[]
        {
            ($"create {ServiceId} binPath= \"{binPath}\" start= auto DisplayName= \"Dockio Sensors\"", 0),
            // 升级时装到新目录（或换了盘）也要把 binPath 改对；create 遇到已存在只会报 1073 不动它。
            ($"config {ServiceId} binPath= \"{binPath}\" start= auto", 0),
            ($"description {ServiceId} \"Dockio sensors and fan control service. Releases all fan channels back to BIOS on stop.\"", 0),
            ($"failure {ServiceId} reset= 86400 actions= restart/5000/restart/10000/restart/30000", 0),
        };

        foreach (var (args, expect) in steps)
        {
            var code = RunSc(args, out var output);
            // 已存在（1073）或不存在（1060，只有 config 可能遇到）不算失败：装服务是幂等的。
            var tolerated = args.StartsWith("create", StringComparison.Ordinal)
                ? output.Contains("1073", StringComparison.Ordinal)
                : args.StartsWith("config", StringComparison.Ordinal)
                    && output.Contains("1060", StringComparison.Ordinal);

            if (code != expect && !tolerated)
            {
                // 不把 sc 的原文回给界面：它的输出是系统 ANSI 代码页，跨语言机器必然乱码。
                // 给稳定码 + 退出码，够界面说清「需要管理员」还是「SCM 拒绝」。
                return "{\"ok\":false,\"reason\":\"sc_failed\",\"step\":\"" + args.Split(' ')[0] + "\",\"exit\":" + code + ",\"hint\":\"service_install_needs_admin\"}";
            }
        }

        // 装完必须重启到新二进制（批 Z / Z1）。
        // 安装器已经把 sidecars\Dockio.Sensors.exe 换成新文件，但已在跑的进程仍持有旧映像：
        // 只看 `sc query` 的 RUNNING 会得到「装的是新版、跑的仍是旧版」。所以这里显式 stop → 等真停 → start。
        var stopCode = RunSc($"stop {ServiceId}", out var stopOut);
        var stopTolerated = stopOut.Contains("1062", StringComparison.Ordinal)   // 本就没在跑
            || stopOut.Contains("1060", StringComparison.Ordinal);              // 服务不存在（兜底）
        if (stopCode != 0 && !stopTolerated)
        {
            return "{\"ok\":false,\"reason\":\"sc_failed\",\"step\":\"stop\",\"exit\":" + stopCode + "}";
        }

        if (!WaitForState("STOPPED", 20000))
        {
            // 停不下来就不要再 start：宁可不装成，也不留一个「旧进程仍持着风扇」的假成功。
            return "{\"ok\":false,\"reason\":\"service_stop_timeout\",\"hint\":\"service_stop_timeout\"}";
        }

        var startCode = RunSc($"start {ServiceId}", out var startOut);
        if (startCode != 0 && !startOut.Contains("1056", StringComparison.Ordinal))
        {
            return "{\"ok\":false,\"reason\":\"sc_failed\",\"step\":\"start\",\"exit\":" + startCode + "}";
        }

        Log("service_installed " + exe + " restarted=true");
        return "{\"ok\":true,\"installed\":\"" + ServiceId + "\",\"pipe\":\"" + PipeName + "\",\"restarted\":true}";
    }

    /// <summary>等 SCM 真到某个状态。发现服务消失（1060）也算到达，调用方按容错处理。</summary>
    private static bool WaitForState(string wanted, int timeoutMs)
    {
        var deadline = Environment.TickCount64 + timeoutMs;
        while (Environment.TickCount64 < deadline)
        {
            var code = RunSc($"query {ServiceId}", out var output);
            if (output.Contains("1060", StringComparison.Ordinal))
            {
                return true;
            }

            // sc 的状态词是英文 token（中文系统也只本地化「状态」这几个字），按 token 判稳。
            if (code == 0 && output.Contains(wanted, StringComparison.Ordinal)
                && !output.Contains("STOP_PENDING", StringComparison.Ordinal))
            {
                return true;
            }

            Thread.Sleep(250);
        }

        return false;
    }

    internal static string UninstallJson()
    {
        RunSc($"stop {ServiceId}", out _);
        var code = RunSc($"delete {ServiceId}", out var output);
        var tolerated = output.Contains("1060", StringComparison.Ordinal); // 服务不存在
        if (code != 0 && !tolerated)
        {
            return "{\"ok\":false,\"reason\":\"sc_failed\",\"exit\":" + code + ",\"hint\":\"service_uninstall_needs_admin\"}";
        }

        return "{\"ok\":true,\"uninstalled\":\"" + ServiceId + "\"}";
    }

    private static int RunSc(string args, out string output)
    {
        var psi = new ProcessStartInfo(Path.Combine(
            Environment.SystemDirectory, "sc.exe"), args)
        {
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            UseShellExecute = false,
            CreateNoWindow = true,
            // sc.exe 的输出是系统 ANSI 代码页（中文系统 936），不指定就会读成乱码。
            StandardOutputEncoding = Encoding.GetEncoding(0),
            StandardErrorEncoding = Encoding.GetEncoding(0),
        };

        using var p = Process.Start(psi);
        output = p.StandardOutput.ReadToEnd() + p.StandardError.ReadToEnd();
        p.WaitForExit(30000);
        return p.ExitCode;
    }
}
