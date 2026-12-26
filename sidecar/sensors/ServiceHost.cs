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
        Program.CloseForService();
        Log("released");
    }

    private void PipeLoop()
    {
        while (!_stopping)
        {
            try
            {
                using var server = CreatePipe();
                server.WaitForConnection();

                using var reader = new StreamReader(server, Utf8NoBom);
                using var writer = new StreamWriter(server, Utf8NoBom) { AutoFlush = true };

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
            catch (Exception ex)
            {
                Log("pipe_error " + ex.GetType().Name + ": " + ex.Message);
                Thread.Sleep(500);
            }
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

    internal static int Install()
    {
        var exe = Environment.ProcessPath;
        if (exe is null)
        {
            Console.Out.Write("{\"ok\":false,\"reason\":\"no_process_path\"}");
            return 4;
        }

        var binPath = "\"" + exe + "\" --service";
        var steps = new (string args, int expect)[]
        {
            ($"create {ServiceId} binPath= \"{binPath}\" start= auto DisplayName= \"Dockio Sensors\"", 0),
            ($"description {ServiceId} \"Dockio 的传感器与风扇服务：读 SuperIO/EC，按界面下发的策略控制风扇，停止时交回 BIOS。\"", 0),
            ($"failure {ServiceId} reset= 86400 actions= restart/5000/restart/10000/restart/30000", 0),
            ($"start {ServiceId}", 0),
        };

        foreach (var (args, expect) in steps)
        {
            var code = RunSc(args, out var output);
            // 已存在（1073）或已在运行（1056）不算失败：装服务是幂等的。
            var tolerated = args.StartsWith("create", StringComparison.Ordinal)
                ? output.Contains("1073", StringComparison.Ordinal)
                : args.StartsWith("start", StringComparison.Ordinal)
                    && output.Contains("1056", StringComparison.Ordinal);

            if (code != expect && !tolerated)
            {
                // 不把 sc 的原文回给界面：它的输出是系统 ANSI 代码页，跨语言机器必然乱码。
                // 给稳定码 + 退出码，够界面说清「需要管理员」还是「SCM 拒绝」。
                Console.Out.Write("{\"ok\":false,\"reason\":\"sc_failed\",\"step\":\"" +
                                  args.Split(' ')[0] + "\",\"exit\":" + code +
                                  ",\"hint\":\"service_install_needs_admin\"}");
                return 5;
            }
        }

        Console.Out.Write("{\"ok\":true,\"installed\":\"" + ServiceId + "\",\"pipe\":\"" + PipeName + "\"}");
        return 0;
    }

    internal static int Uninstall()
    {
        RunSc($"stop {ServiceId}", out _);
        var code = RunSc($"delete {ServiceId}", out var output);
        var tolerated = output.Contains("1060", StringComparison.Ordinal); // 服务不存在
        if (code != 0 && !tolerated)
        {
            Console.Out.Write("{\"ok\":false,\"reason\":\"sc_failed\",\"exit\":" + code + ",\"hint\":\"service_uninstall_needs_admin\"}");
            return 5;
        }

        Console.Out.Write("{\"ok\":true,\"uninstalled\":\"" + ServiceId + "\"}");
        return 0;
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
