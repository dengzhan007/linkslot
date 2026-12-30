//! On-demand `linkslot-web` daemon.
//!
//! Spawned by the handheld main process with a piped stdio IPC channel:
//! stdin/stdout carry length-prefixed JSON envelopes (`slot-web-proto`),
//! stderr is the log stream.  It serves the same HTTP API as the legacy
//! in-process server while routing realtime state through IPC.

use std::io::BufReader;
use std::net::TcpListener;
use std::path::PathBuf;
use std::time::Duration;

use linkslot_web::web::{self, Shared};
use linkslot_web::ipc::Remote;
use slot_web_proto::{
    envelope_for, parse_envelope, read_frame, write_frame, Fatal, Init, Message, Ready,
    BUILD_ID, PROTO_VERSION,
};

fn fatal(message: &str) -> i32 {
    eprintln!("slot: web: {message}");
    let env = envelope_for(1, &Message::Fatal(Fatal {
        message: message.to_string(),
    }))
    .ok();
    if let Some(env) = env {
        let mut out = std::io::stdout();
        let _ = write_frame(&mut out, &env);
    }
    1
}

fn parse_args() -> Result<(Option<PathBuf>, Option<(u32, u32)>, u16, u16, u64, Option<String>), String> {
    let mut root = None;
    #[cfg(debug_assertions)]
    let mut stall_ms = 0u64;
    #[cfg(not(debug_assertions))]
    let stall_ms = 0u64;
    let mut canvas = None;
    let mut port_start = web::PORT_START;
    let mut port_end = web::PORT_END;
    let mut ipc_stdio = false;
    let mut ip: Option<String> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--ipc-stdio" => ipc_stdio = true,
            #[cfg(debug_assertions)]
            "--test-stall-ms" => {
                stall_ms = args
                    .next()
                    .ok_or_else(|| "--test-stall-ms 缺少参数".to_string())?
                    .parse::<u64>()
                    .map_err(|_| "无效的 --test-stall-ms".to_string())?;
            }
            "--root" => {
                root = Some(PathBuf::from(
                    args.next().ok_or_else(|| "--root 缺少参数".to_string())?,
                ));
            }
            "--canvas" => {
                let raw = args.next().ok_or_else(|| "--canvas 缺少参数".to_string())?;
                let (w, h) = raw
                    .split_once('x')
                    .ok_or_else(|| format!("--canvas 格式应为 WxH：{raw}"))?;
                let w = w.parse::<u32>().map_err(|_| "无效的画布宽度".to_string())?;
                let h = h.parse::<u32>().map_err(|_| "无效的画布高度".to_string())?;
                canvas = Some((w, h));
            }
            "--port-start" => {
                port_start = args
                    .next()
                    .ok_or_else(|| "--port-start 缺少参数".to_string())?
                    .parse::<u16>()
                    .map_err(|_| "无效的起始端口".to_string())?;
            }
            "--port-end" => {
                port_end = args
                    .next()
                    .ok_or_else(|| "--port-end 缺少参数".to_string())?
                    .parse::<u16>()
                    .map_err(|_| "无效的结束端口".to_string())?;
            }
            "--ip" => {
                ip = Some(
                    args.next()
                        .ok_or_else(|| "--ip 缺少参数".to_string())?,
                );
            }
            other => return Err(format!("未知参数：{other}")),
        }
    }
    if !ipc_stdio {
        return Err("linkslot-web 只能由主程序通过 --ipc-stdio 按需启动".to_string());
    }
    if port_start > port_end {
        return Err("端口范围无效".to_string());
    }
    Ok((root, canvas, port_start, port_end, stall_ms, ip))
}

fn run() -> i32 {
    let (arg_root, arg_canvas, port_start, port_end, stall_ms, arg_ip) = match parse_args() {
        Ok(parsed) => parsed,
        Err(error) => return fatal(&error),
    };
    #[cfg(debug_assertions)]
    if stall_ms > 0 {
        std::thread::sleep(Duration::from_millis(stall_ms));
    }
    #[cfg(not(debug_assertions))]
    let _ = stall_ms;
    let mut reader = BufReader::new(std::io::stdin());
    let first = match read_frame(&mut reader) {
        Ok(Some(env)) => env,
        Ok(None) => return 0,
        Err(error) => return fatal(&format!("读取初始化消息失败：{error}")),
    };
    let init: Init = match parse_envelope(&first) {
        Ok(Message::Init(init)) => init,
        Ok(other) => return fatal(&format!("首条消息不是 init：{other:?}")),
        Err(error) => return fatal(&format!("初始化消息无效：{error}")),
    };
    if init.proto != PROTO_VERSION || init.build_id != BUILD_ID {
        return fatal(&format!(
            "Web 组件版本不匹配：主程序协议 {} / 版本 {}，本组件协议 {} / 版本 {}",
            init.proto, init.build_id, PROTO_VERSION, BUILD_ID
        ));
    }
    if let Some(root) = &arg_root {
        if root != &PathBuf::from(&init.root) {
            return fatal("命令行 root 与初始化 root 不一致");
        }
    }
    if let Some(canvas) = arg_canvas {
        if canvas != init.canvas {
            return fatal("命令行画布与初始化画布不一致");
        }
    }
    let root = PathBuf::from(&init.root);
    if !root.is_dir() {
        return fatal(&format!("卡片根目录不存在：{}", root.display()));
    }
    let canvas = init.canvas;

    let known_ip = arg_ip
        .as_deref()
        .map(str::trim)
        .filter(|ip| !ip.is_empty())
        .map(str::to_string);
    #[cfg(feature = "device")]
    let ip = match known_ip {
        Some(ip) => ip,
        None => match linkslot_web::wifi_job::status_sync(&root) {
            Ok(linkslot_web::wifi_job::WifiStatus::Connected { ip, .. })
                if !ip.trim().is_empty() =>
            {
                ip.trim().to_string()
            }
            _ => return fatal("请先在 网络 → WiFi 连接 中连接 WiFi"),
        },
    };
    #[cfg(not(feature = "device"))]
    let ip =
        known_ip.unwrap_or_else(|| web::host_ipv4().unwrap_or_else(|| "127.0.0.1".to_string()));

    let mut listener = None;
    let mut last_error = String::new();
    for port in port_start..=port_end {
        match TcpListener::bind(("0.0.0.0", port)) {
            Ok(bound) => {
                listener = Some(bound);
                break;
            }
            Err(error) => last_error = error.to_string(),
        }
    }
    let listener = match listener {
        Some(listener) => listener,
        None => {
            return fatal(&format!(
                "Web 端口 {port_start}-{port_end} 均不可用：{last_error}"
            ))
        }
    };
    // `serve()` polls a non-blocking listener so IPC shutdown works even on
    // PaperPlaneOS where the loopback interface is down.
    if let Err(error) = listener.set_nonblocking(true) {
        return fatal(&format!("无法设置 Web 监听为非阻塞：{error}"));
    }
    let port = match listener.local_addr() {
        Ok(addr) => addr.port(),
        Err(error) => return fatal(&format!("无法读取 Web 监听端口：{error}")),
    };

    let remote = Remote::new(Box::new(std::io::stdout()));
    let shared = Shared::new_remote(
        root.clone(),
        &ip,
        port,
        canvas,
        remote.clone(),
        init.writable,
        Some(init.developer_mode),
    );
    remote.start_reader(reader);
    linkslot_web::upgrade::cleanup_stale_temps(&root);

    let ready = Ready {
        proto: PROTO_VERSION,
        build_id: BUILD_ID.to_string(),
        pid: std::process::id(),
        port,
        url: format!("http://{ip}:{port}"),
    };
    if let Err(error) = remote.notify(&Message::Ready(ready)) {
        eprintln!("slot: web: 发送就绪消息失败：{error}");
        return 1;
    }
    eprintln!("slot: web: listening on http://{ip}:{port} (pid {})", std::process::id());
    // The daemon exits cleanly on IPC EOF/shutdown; accept_loop polls the
    // non-blocking listener every 25 ms, so no loopback wake-up is required.
    web::serve(listener, shared.clone());
    shared.request_shutdown_for_daemon();
    0
}

fn main() {
    std::process::exit(run());
}
