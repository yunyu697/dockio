// Dockio 传感器 sidecar。
//
// 只做一件事：打开 LibreHardwareMonitor 的传感器树，把「读得到什么」原样吐成 JSON，然后退出。
// 不做任何写操作（不改 PWM、不设策略、不写注册表），所以它是只读的一次性进程。
//
// 为什么单独一个进程：LHM 要读 SuperIO/EC 必须加载内核驱动，也就必须提权；
// 让 Dockio 主进程常驻提权不值得，所以做成「点一次、提权一次、读完即退」。
//
// 输出（stdout 或 --out 指定的文件）：
//   {
//     "ok": true,
//     "collectedAt": "2026-12-26T21:40:12+08:00",
//     "elevated": true,
//     "hardwareCount": 9,
//     "readings": [
//       { "hardware": "Cpu:Intel Core i9-9900K", "kind": "Cpu", "type": "Temperature",
//         "name": "CPU Package", "value": 62.0, "unit": "°C" }, ...
//     ]
//   }
// 失败时 ok=false 并带 reason（例如驱动加载不了），绝不返回 0 值冒充读数。

using System.Globalization;
using System.Runtime.Versioning;
using System.Security.Principal;
using System.Text;
using System.Text.Json;
using LibreHardwareMonitor.Hardware;

namespace Dockio.Sensors;

[SupportedOSPlatform("windows")]
internal static class Program
{
    private static int Main(string[] args)
    {
        string outPath = null;
        for (var i = 0; i < args.Length; i++)
        {
            if (args[i] is "--out" && i + 1 < args.Length)
            {
                outPath = args[i + 1];
                i++;
            }
        }

        var payload = Collect();
        var json = JsonSerializer.Serialize(payload, JsonOptions);
        if (outPath is null)
        {
            Console.Out.Write(json);
        }
        else
        {
            File.WriteAllText(outPath, json, new UTF8Encoding(false));
        }

        return payload.Ok ? 0 : 3;
    }

    private static readonly JsonSerializerOptions JsonOptions = new()
    {
        WriteIndented = false,
        Encoder = System.Text.Encodings.Web.JavaScriptEncoder.UnsafeRelaxedJsonEscaping,
    };

    private static Payload Collect()
    {
        var payload = new Payload
        {
            CollectedAt = DateTimeOffset.Now.ToString("O", CultureInfo.InvariantCulture),
            Elevated = IsElevated(),
        };

        var computer = new Computer
        {
            IsCpuEnabled = true,
            IsMotherboardEnabled = true,
            IsControllerEnabled = true,
            IsGpuEnabled = true,
            IsStorageEnabled = true,
            IsMemoryEnabled = true,
            IsPsuEnabled = true,
            IsNetworkEnabled = false,
            IsBatteryEnabled = false,
        };

        try
        {
            computer.Open();
        }
        catch (Exception ex)
        {
            payload.Ok = false;
            payload.Reason = "open_failed:" + ex.GetType().Name + ":" + ex.Message;
            return payload;
        }

        try
        {
            foreach (var hw in computer.Hardware)
            {
                Walk(hw, hw.HardwareType.ToString(), hw.Name, payload.Readings);
                payload.HardwareCount++;
            }
        }
        catch (Exception ex)
        {
            payload.Ok = false;
            payload.Reason = "walk_failed:" + ex.GetType().Name + ":" + ex.Message;
            return payload;
        }
        finally
        {
            try { computer.Close(); } catch { }
        }

        payload.Ok = true;
        return payload;
    }

    // 递归走子硬件（主板上的 SuperIO/EC 在 SubHardware 里，风扇转速就在那一层）。
    private static void Walk(IHardware hw, string kind, string path, List<Reading> sink)
    {
        try { hw.Update(); } catch { }

        foreach (var sub in hw.SubHardware)
        {
            Walk(sub, kind, path + " / " + sub.Name, sink);
        }

        foreach (var s in hw.Sensors)
        {
            if (s.Value is null)
            {
                continue; // 读不到就是读不到，不放 0
            }

            var v = s.Value.Value;
            if (float.IsNaN(v) || float.IsInfinity(v))
            {
                continue;
            }

            sink.Add(new Reading
            {
                Hardware = path,
                Kind = kind,
                Type = s.SensorType.ToString(),
                Name = s.Name,
                Value = Math.Round(v, 3),
                Unit = UnitOf(s.SensorType),
            });
        }
    }

    private static string UnitOf(SensorType t) => t switch
    {
        SensorType.Temperature => "°C",
        SensorType.Fan => "RPM",
        SensorType.Control => "%",
        SensorType.Voltage => "V",
        SensorType.Power => "W",
        SensorType.Clock => "MHz",
        SensorType.Load => "%",
        SensorType.Data => "GB",
        SensorType.SmallData => "MB",
        SensorType.Throughput => "B/s",
        _ => "",
    };

    private static bool IsElevated()
    {
        using var identity = WindowsIdentity.GetCurrent();
        return new WindowsPrincipal(identity).IsInRole(WindowsBuiltInRole.Administrator);
    }

    private sealed class Payload
    {
        public bool Ok { get; set; }
        public string CollectedAt { get; set; }
        public bool Elevated { get; set; }
        public int HardwareCount { get; set; }
        public string Reason { get; set; }
        public List<Reading> Readings { get; set; } = new();
    }

    private sealed class Reading
    {
        public string Hardware { get; set; }
        public string Kind { get; set; }
        public string Type { get; set; }
        public string Name { get; set; }
        public double Value { get; set; }
        public string Unit { get; set; }
    }
}
