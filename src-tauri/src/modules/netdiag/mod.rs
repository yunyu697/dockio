//! 网络诊断：DNS 解析耗时、TCP 连接耗时、出口 IP。诊断全程只读。
//! 修复动作在 repair 子模块：写操作，只在用户点按钮时执行白名单命令。

pub mod repair;

use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

/// 一个诊断目标。`name` 是稳定键（`gateway`/`github`/…），界面据此取本地化名称；
/// `host` / `port` 才是真实探测对象。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProbeTarget {
    pub name: String,
    pub host: String,
    pub port: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProbeResult {
    pub name: String,
    /// `tcp` 或 `icmp`：ICMP 行没有端口，`connect_ms` 是往返时延。
    pub kind: String,
    pub host: String,
    pub port: u16,
    /// 域名解析耗时；传入的是 IP 字面量时为 `None`。
    pub dns_ms: Option<u64>,
    pub addresses: Vec<String>,
    /// 建立 TCP 连接的耗时；解析失败时为 `None`。
    pub connect_ms: Option<u64>,
    pub ok: bool,
    /// 失败原因的分类键（`dns`/`empty`/`connect`/`icmp`），界面据此取本地化说明；
    /// `error` 只放系统原始错误文本，不含任何译文。
    pub error_kind: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EgressResult {
    /// 取到的公网出口 IP；失败为 `None`。
    pub ip: Option<String>,
    /// 查询用的服务名，界面上要能说清数据从哪来。
    pub source: String,
    /// 依次试过的服务名；第一个成功即停，全失败时这里是完整的尝试链。
    pub attempts: Vec<String>,
    pub elapsed_ms: u64,
    /// 失败分类键（`http`/`invalid`），界面据此取本地化说明。
    pub error_kind: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiagnosticsReport {
    pub probes: Vec<ProbeResult>,
    pub egress: EgressResult,
    /// 本机默认网关（Windows 上通常就是路由器），取不到则 `None`。
    pub gateway: Option<String>,
    pub checked_at_ms: u64,
}

/// 一轮诊断的完整结果：`report` 是这次，`previous` 是上一次（没有历史时为 `None`）。
/// 两者一起返回，界面才能直接说「哪一层比上次慢了」，也免了「先存再读」的顺序歧义。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiagnosticsRun {
    pub report: DiagnosticsReport,
    pub previous: Option<DiagnosticsReport>,
}

/// 只留最近这么多轮。诊断页的价值在「和上次比」，不在翻旧账，
/// 留 20 轮够看出趋势，也不会让 store 无限长大。
pub const HISTORY_LIMIT: usize = 20;

/// 把这一轮记录进历史，返回被顶替前的上一条。抽成纯函数是为了能脱离文件做单测：
/// 顺序、上限、以及「第一次没有基线」三件事都在这里定死。
pub fn history_after(
    runs: &mut Vec<DiagnosticsReport>,
    report: DiagnosticsReport,
) -> Option<DiagnosticsReport> {
    let previous = runs.last().cloned();
    runs.push(report);
    if runs.len() > HISTORY_LIMIT {
        let drop = runs.len() - HISTORY_LIMIT;
        runs.drain(0..drop);
    }
    previous
}

/// 默认 TCP 目标：覆盖「代码托管 / 微软 / 公共 DNS / 国内站点 / 本机回环」五类，
/// 任意一类失败都能直接指出是哪一层断的。网关不在这里：路由器基本不开 TCP 端口，
/// 用 TCP 探它会把「网络完全正常」判成「本机到路由器不通」，它走 ICMP。
pub fn default_targets() -> Vec<ProbeTarget> {
    vec![
        ProbeTarget {
            name: "github".into(),
            host: "github.com".into(),
            port: 443,
        },
        ProbeTarget {
            name: "microsoft".into(),
            host: "www.microsoft.com".into(),
            port: 443,
        },
        ProbeTarget {
            name: "cloudflare".into(),
            host: "1.1.1.1".into(),
            port: 443,
        },
        ProbeTarget {
            name: "baidu".into(),
            host: "www.baidu.com".into(),
            port: 443,
        },
        ProbeTarget {
            name: "loopback".into(),
            host: "127.0.0.1".into(),
            port: 135,
        },
    ]
}

/// 走 `ToSocketAddrs`（即系统 getaddrinfo）解析，再逐地址尝试连接。
pub fn probe(target: &ProbeTarget, timeout: Duration) -> ProbeResult {
    let mut result = ProbeResult {
        name: target.name.clone(),
        kind: "tcp".into(),
        host: target.host.clone(),
        port: target.port,
        dns_ms: None,
        addresses: Vec::new(),
        connect_ms: None,
        ok: false,
        error_kind: None,
        error: None,
    };

    let literal: Option<SocketAddr> = format!("{}:{}", target.host, target.port).parse().ok();
    let addrs: Vec<SocketAddr> = match literal {
        Some(addr) => vec![addr],
        None => {
            let started = Instant::now();
            match (target.host.as_str(), target.port).to_socket_addrs() {
                Ok(iter) => {
                    result.dns_ms = Some(started.elapsed().as_millis() as u64);
                    iter.collect()
                }
                Err(err) => {
                    result.dns_ms = Some(started.elapsed().as_millis() as u64);
                    result.error_kind = Some("dns".into());
                    result.error = Some(err.to_string());
                    return result;
                }
            }
        }
    };

    if addrs.is_empty() {
        result.error_kind = Some("empty".into());
        result.error = Some("no address returned".into());
        return result;
    }
    result.addresses = addrs.iter().map(|a| a.ip().to_string()).collect::<Vec<_>>();

    let mut last_error: Option<String> = None;
    for addr in &addrs {
        let started = Instant::now();
        match TcpStream::connect_timeout(addr, timeout) {
            Ok(_) => {
                result.connect_ms = Some(started.elapsed().as_millis() as u64);
                result.ok = true;
                result.error = None;
                return result;
            }
            Err(err) => {
                last_error = Some(err.to_string());
            }
        }
    }
    result.error_kind = Some("connect".into());
    result.error = Some(last_error.unwrap_or_else(|| "unknown".into()));
    result
}

/// 从 `ping` 的输出里取往返时延。返回 `None` 表示根本没有回包（没有任何 `TTL=`）。
///
/// 各语言版本的 Windows 都保留 `TTL=` 字面量，但「时间/time」写法不同、且
/// `<1ms` 没有数字，所以这里先定位 `TTL=`，再在它前面回退找毫秒值：有数字就是
/// 数字，`<1ms` 记为 1，找不到就返回 `Some(0)`（有回包但读不出时间）。
pub fn rtt_from_ping(text: &str) -> Option<u64> {
    let lower = text.to_lowercase();
    let ttl_at = lower.find("ttl=")?;
    let head = &lower[..ttl_at];
    let Some(ms_at) = head.rfind("ms") else {
        return Some(0);
    };
    let digits: String = head[..ms_at]
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    Some(digits.parse().unwrap_or(1))
}

/// 用系统 `ping` 探网关。ICMP 不需要管理员权限，也不受「路由器开没开 TCP 端口」影响——
/// 后者正是用 TCP 443 探网关时的假阴性来源。
pub fn gateway_probe(host: &str, timeout: Duration) -> ProbeResult {
    let wait_ms = timeout.as_millis().clamp(100, 5000).to_string();
    let mut result = ProbeResult {
        name: "gateway".into(),
        kind: "icmp".into(),
        host: host.to_string(),
        port: 0,
        dns_ms: None,
        addresses: vec![host.to_string()],
        connect_ms: None,
        ok: false,
        error_kind: None,
        error: None,
    };
    match std::process::Command::new("ping")
        .args(["-n", "1", "-w", &wait_ms, "-4", host])
        .creation_flags_hide()
        .output()
    {
        Ok(output) => {
            let text = String::from_utf8_lossy(&output.stdout);
            match rtt_from_ping(&text) {
                Some(rtt) => {
                    result.connect_ms = Some(rtt);
                    result.ok = true;
                }
                None => {
                    let tail = text
                        .lines()
                        .map(str::trim)
                        .filter(|l| !l.is_empty())
                        .last()
                        .unwrap_or("no reply")
                        .to_string();
                    result.error_kind = Some("icmp".into());
                    result.error = Some(tail);
                }
            }
        }
        Err(err) => {
            result.error_kind = Some("icmp".into());
            result.error = Some(err.to_string());
        }
    }
    result
}

/// 读默认网关：`route print 0.0.0.0` 太脆，直接用 PowerShell 的 CIM 查询会拖慢首屏，
/// 这里解析 `netstat -rn` 的首条默认路由。
pub fn default_gateway() -> Option<String> {
    let output = std::process::Command::new("route")
        .args(["print", "-4"])
        .creation_flags_hide()
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    for line in text.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        // 目标网络 掩码 网关 接口 跃点数
        if fields.len() >= 5 && fields[0] == "0.0.0.0" && fields[1] == "0.0.0.0" {
            let gw = fields[2];
            if gw != "在链路上" && gw != "On-link" && gw.parse::<std::net::Ipv4Addr>().is_ok() {
                return Some(gw.to_string());
            }
        }
    }
    None
}

/// 出口 IP 的候选服务，按顺序试、先答先得。第一家挂了不等于出口有问题，**全挂**才是，
/// 所以这里不能只问一家——否则对方下线就会把结论误判成「出口/分流坏了」。
///
/// 全部走明文 HTTP（80），刻意不上 TLS：诊断工具要能在证书链出问题时仍然答得出
/// 「出口是哪个」。
pub const EGRESS_SOURCES: [(&str, &str); 3] = [
    ("api.ipify.org", "/"),
    ("ifconfig.me", "/ip"),
    ("icanhazip.com", "/"),
];

/// 从响应正文里取出口 IP：容忍首尾空白和 `\r`，其余一律判非法——服务商返回的
/// 限流页、跳转页都很长，绝不能截一段当 IP 显示出来。
pub fn parse_egress_body(body: &str) -> Option<String> {
    let trimmed = body.trim();
    trimmed.parse::<std::net::IpAddr>().ok().map(|ip| ip.to_string())
}

/// 公网出口 IP：多源依次回退，`attempts` 记录完整尝试链，界面据此说清数据从哪来。
pub fn egress_ip(timeout: Duration) -> EgressResult {
    let started = Instant::now();
    let mut attempts: Vec<String> = Vec::new();
    let mut last_kind = "http";
    let mut last_error = String::new();

    for (host, path) in EGRESS_SOURCES {
        attempts.push(host.to_string());
        match query_plain_http(host, 80, path, timeout) {
            Ok(body) => match parse_egress_body(&body) {
                Some(ip) => {
                    return EgressResult {
                        ip: Some(ip),
                        source: host.to_string(),
                        attempts,
                        elapsed_ms: started.elapsed().as_millis() as u64,
                        error_kind: None,
                        error: None,
                    }
                }
                None => {
                    last_kind = "invalid";
                    last_error = format!("{host}: response is not an IP");
                }
            },
            Err(err) => {
                last_kind = "http";
                last_error = err;
            }
        }
    }

    EgressResult {
        ip: None,
        source: attempts.last().cloned().unwrap_or_default(),
        attempts,
        elapsed_ms: started.elapsed().as_millis() as u64,
        error_kind: Some(last_kind.into()),
        error: Some(last_error),
    }
}

/// 取 HTTP 响应正文（不含头部）。抽成独立函数是为了能对解析逻辑做单测。
pub fn body_of_http_response(raw: &str) -> Option<&str> {
    raw.split_once("\r\n\r\n").map(|(_, body)| body)
}

fn query_plain_http(
    host: &str,
    port: u16,
    path: &str,
    timeout: Duration,
) -> Result<String, String> {
    let addr = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("resolve {host}: {e}"))?
        .next()
        .ok_or_else(|| format!("{host} has no usable address"))?;
    let mut stream =
        TcpStream::connect_timeout(&addr, timeout).map_err(|e| format!("connect {host}: {e}"))?;
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    let request = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .map_err(|e| format!("send: {e}"))?;

    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .map_err(|e| format!("read: {e}"))?;
    let text = String::from_utf8_lossy(&raw);
    body_of_http_response(&text)
        .map(|s| s.to_string())
        .ok_or_else(|| "response has no body".to_string())
}

/// 一次跑完所有目标 + 出口 IP。目标之间串行：并发会让「谁慢」失去意义，而
/// 诊断要的正是每一段的真实耗时。
pub fn run(timeout: Duration) -> DiagnosticsReport {
    let gateway = default_gateway();
    let mut probes = Vec::new();
    if let Some(gw) = gateway.as_deref() {
        probes.push(gateway_probe(gw, timeout));
    }
    probes.extend(default_targets().iter().map(|t| probe(t, timeout)));
    DiagnosticsReport {
        probes,
        egress: egress_ip(timeout),
        gateway,
        checked_at_ms: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn body_is_taken_after_the_first_blank_line() {
        assert_eq!(
            body_of_http_response("HTTP/1.1 200 OK\r\nServer: x\r\n\r\n203.0.113.9\n"),
            Some("203.0.113.9\n")
        );
    }

    #[test]
    fn missing_blank_line_is_an_error() {
        assert_eq!(body_of_http_response("HTTP/1.1 500 Oops\r\n"), None);
    }

    #[test]
    fn ip_literals_skip_dns_timing() {
        let target = ProbeTarget {
            name: "loop".into(),
            host: "127.0.0.1".into(),
            port: 9,
        };
        let result = probe(&target, Duration::from_millis(120));
        assert!(result.dns_ms.is_none(), "IP 字面量不应有解析耗时");
        assert_eq!(result.addresses, vec!["127.0.0.1".to_string()]);
        assert!(!result.ok, "9 端口通常没有服务，应判失败");
        assert!(result.error.is_some());
    }

    #[test]
    fn default_targets_keep_their_order() {
        let targets = default_targets();
        let names: Vec<&str> = targets.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["github", "microsoft", "cloudflare", "baidu", "loopback"]
        );
    }

    #[test]
    fn ping_rtt_reads_both_locales() {
        // 中文与英文的 ping 输出，时间写法不同，TTL 相同。
        let zh = "正在 Ping 192.168.1.1 具有 32 字节的数据:\r\n来自 192.168.1.1 的回复: 字节=32 时间=3ms TTL=64";
        let en = "Pinging 192.168.1.1 with 32 bytes of data:\r\nReply from 192.168.1.1: bytes=32 time=14ms TTL=64";
        assert_eq!(rtt_from_ping(zh), Some(3));
        assert_eq!(rtt_from_ping(en), Some(14));
    }

    #[test]
    fn ping_rtt_treats_sub_millisecond_as_one() {
        let zh = "来自 192.168.1.1 的回复: 字节=32 时间<1ms TTL=64";
        assert_eq!(rtt_from_ping(zh), Some(1));
    }

    #[test]
    fn ping_without_ttl_means_no_reply() {
        let lost = "正在 Ping 10.255.255.1 具有 32 字节的数据:\r\n请求超时。\r\n\r\n10.255.255.1 的 Ping 统计信息:";
        assert_eq!(rtt_from_ping(lost), None);
    }

    #[test]
    fn egress_body_keeps_only_a_bare_ip() {
        assert_eq!(
            parse_egress_body("203.0.113.9\n"),
            Some("203.0.113.9".to_string())
        );
        assert_eq!(
            parse_egress_body("  2001:db8::1 \r\n"),
            Some("2001:db8::1".to_string())
        );
        // 限流页/跳转页不能被截一段当 IP。
        assert_eq!(parse_egress_body("<html><body>rate limited</body></html>"), None);
        assert_eq!(parse_egress_body(""), None);
    }

    #[test]
    fn egress_sources_are_ordered_and_distinct() {
        let hosts: Vec<&str> = EGRESS_SOURCES.iter().map(|(h, _)| *h).collect();
        assert_eq!(hosts[0], "api.ipify.org", "首选保持原服务，便于对照历史");
        assert!(hosts.len() >= 2, "至少要有第二个源，否则单点故障照旧");
        let mut sorted = hosts.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), hosts.len(), "候选源不应重复");
    }

    fn report_at(checked_at_ms: u64) -> DiagnosticsReport {
        DiagnosticsReport {
            probes: Vec::new(),
            egress: EgressResult {
                ip: None,
                source: String::new(),
                attempts: Vec::new(),
                elapsed_ms: 0,
                error_kind: None,
                error: None,
            },
            gateway: None,
            checked_at_ms,
        }
    }

    #[test]
    fn first_run_has_no_baseline() {
        let mut runs = Vec::new();
        assert!(history_after(&mut runs, report_at(1)).is_none());
        assert_eq!(runs.len(), 1);
    }

    #[test]
    fn history_returns_the_previous_run() {
        let mut runs = vec![report_at(1)];
        let previous = history_after(&mut runs, report_at(2)).expect("有历史就该有基线");
        assert_eq!(previous.checked_at_ms, 1);
        assert_eq!(runs.last().map(|r| r.checked_at_ms), Some(2));
    }

    #[test]
    fn history_keeps_only_the_limit_and_drops_the_oldest() {
        let mut runs: Vec<DiagnosticsReport> = (0..HISTORY_LIMIT as u64).map(report_at).collect();
        history_after(&mut runs, report_at(99));
        assert_eq!(runs.len(), HISTORY_LIMIT);
        assert_eq!(runs.first().map(|r| r.checked_at_ms), Some(1), "最老的一条应被丢掉");
        assert_eq!(runs.last().map(|r| r.checked_at_ms), Some(99));
    }

    #[test]
    fn a_stored_report_round_trips() {
        // 历史是落盘的 JSON：字段少一个或改名，读回来就只剩默认值，
        // 界面会把「没有基线」和「基线全空」混为一谈。
        let original = report_at(7);
        let text = serde_json::to_string(&original).unwrap();
        let back: DiagnosticsReport = serde_json::from_str(&text).unwrap();
        assert_eq!(back.checked_at_ms, 7);
        assert!(back.probes.is_empty());
    }

    /// 真机自检：`cargo test netdiag -- --ignored --nocapture`。它真的打网络，
    /// 所以在常规测试里保持忽略；但它能在不开界面、不占前台的前提下证明整条
    /// 链路确实可用（网关 ICMP + 四类站点 + 出口 IP）。
    #[test]
    #[ignore = "hits the real network"]
    fn a_real_run_reports_every_layer() {
        let report = run(Duration::from_millis(1500));
        assert!(report.checked_at_ms > 0);
        assert!(report.gateway.is_some(), "本机应能读到默认网关");
        let first = &report.probes[0];
        assert_eq!(first.name, "gateway");
        assert_eq!(first.kind, "icmp");
        assert!(first.ok, "网关应回 ICMP：{:?}", first.error);
        for probe in &report.probes {
            if probe.kind == "icmp" {
                continue;
            }
            if probe.host.parse::<std::net::IpAddr>().is_ok() {
                assert!(probe.dns_ms.is_none(), "{} 是 IP 字面量", probe.host);
            } else {
                assert!(probe.dns_ms.is_some(), "{} 应计入解析耗时", probe.host);
            }
        }
        println!(
            "gateway={:?} egress={:?} targets={}",
            report.gateway,
            report.egress.ip,
            report.probes.len()
        );
    }
}

/// Windows 下隐藏子进程控制台窗口，避免 `route print` 闪出一个黑框。
trait HideWindow {
    fn creation_flags_hide(&mut self) -> &mut Self;
}

impl HideWindow for std::process::Command {
    fn creation_flags_hide(&mut self) -> &mut Self {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            self.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        self
    }
}
