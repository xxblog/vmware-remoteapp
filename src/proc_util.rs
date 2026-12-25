use crate::win_api;
use std::fs;
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const UTF8_BOM: &[u8; 3] = &[0xEF, 0xBB, 0xBF];

/// 将字符串转义为 PowerShell 单引号字面量内部安全文本（`'` -> `''`）
pub(crate) fn ps_single_quote_escape(raw: &str) -> String {
    raw.replace('\'', "''")
}

/// 将 UTF-8 文本带 BOM 一次性预分配写盘（确保 Win7 PowerShell 2.0 ~ Win11 均正确识别中文）
pub(crate) fn write_utf8_bom_file(path: &Path, content: &str) -> Result<(), String> {
    let mut buf = Vec::with_capacity(UTF8_BOM.len() + content.len());
    buf.extend_from_slice(UTF8_BOM);
    buf.extend_from_slice(content.as_bytes());
    fs::write(path, buf).map_err(|e| format!("写入临时脚本失败: {}", e))
}

/// 合并子进程标准输出与错误输出为简洁可读的错误摘要
pub(crate) fn format_cmd_error(stdout: &str, stderr: &str) -> String {
    let out = stdout.trim();
    let err = stderr.trim();
    match (out.is_empty(), err.is_empty()) {
        (true, true) => String::new(),
        (false, true) => out.to_string(),
        (true, false) => err.to_string(),
        (false, false) => format!("{} {}", out, err),
    }
}

/// 统一带超时的子进程执行器（异步双管读取防缓冲死锁 + 指数退避轮询 + 超时强杀 + GBK/UTF-8 智能解码）
pub(crate) fn run_cmd_with_timeout(
    cmd: &mut Command,
    timeout: Duration,
) -> Result<(bool, String, String), String> {
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("启动外部进程失败: {}", e))?;

    let mut out_pipe = child.stdout.take();
    let mut err_pipe = child.stderr.take();

    let t_out = thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut p) = out_pipe {
            let _ = p.read_to_end(&mut buf);
        }
        buf
    });
    let t_err = thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut p) = err_pipe {
            let _ = p.read_to_end(&mut buf);
        }
        buf
    });

    let start = Instant::now();
    let mut poll_ms: u64 = 2;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = t_out.join();
                    let _ = t_err.join();
                    return Err(format!(
                        "命令执行超时（已超过 {} 秒），已自动终止以防卡死",
                        timeout.as_secs()
                    ));
                }
                thread::sleep(Duration::from_millis(poll_ms));
                poll_ms = (poll_ms * 2).min(30);
            }
            Err(e) => {
                let _ = child.kill();
                let _ = t_out.join();
                let _ = t_err.join();
                return Err(format!("等待子进程异常: {}", e));
            }
        }
    };

    let out_bytes = t_out.join().unwrap_or_default();
    let err_bytes = t_err.join().unwrap_or_default();
    Ok((
        status.success(),
        win_api::decode_windows_bytes(&out_bytes),
        win_api::decode_windows_bytes(&err_bytes),
    ))
}

/// 将脚本文本写入临时 UTF-8 BOM `.ps1` 文件、以隐藏窗口无配置方式执行并自动清理临时文件
pub(crate) fn run_temp_ps1(
    prefix: &str,
    script: &str,
    timeout: Duration,
) -> Result<(bool, String, String), String> {
    let tmp_ps = std::env::temp_dir().join(format!(
        "{}_{}.ps1",
        prefix,
        &uuid::Uuid::new_v4().to_string()[..8]
    ));
    write_utf8_bom_file(&tmp_ps, script)?;

    let mut cmd = Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-ExecutionPolicy",
        "Bypass",
        "-WindowStyle",
        "Hidden",
        "-File",
        &tmp_ps.to_string_lossy(),
    ])
    .creation_flags(win_api::CREATE_NO_WINDOW);

    let res = run_cmd_with_timeout(&mut cmd, timeout);
    let _ = fs::remove_file(&tmp_ps);
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ps_escape_and_error_formatting() {
        assert_eq!(ps_single_quote_escape(r"C:\User's\App"), r"C:\User''s\App");
        assert_eq!(format_cmd_error("  ", "\n"), "");
        assert_eq!(format_cmd_error(" out ", ""), "out");
        assert_eq!(format_cmd_error("", " err "), "err");
        assert_eq!(format_cmd_error(" out ", " err "), "out err");
    }

    #[test]
    fn test_write_utf8_bom_file_exact_bytes() {
        let p = std::env::temp_dir().join(format!("vmra_bom_test_{}.ps1", uuid::Uuid::new_v4()));
        write_utf8_bom_file(&p, "Write-Output '中文'").unwrap();
        let bytes = fs::read(&p).unwrap();
        let _ = fs::remove_file(&p);
        assert_eq!(&bytes[..3], &[0xEF, 0xBB, 0xBF]);
        assert_eq!(std::str::from_utf8(&bytes[3..]).unwrap(), "Write-Output '中文'");
    }

    #[test]
    fn test_run_cmd_with_timeout_kills_hung_process() {
        let mut cmd = Command::new("powershell.exe");
        cmd.args(["-NoProfile", "-Command", "Start-Sleep -Seconds 10"])
            .creation_flags(win_api::CREATE_NO_WINDOW);
        let t0 = Instant::now();
        let res = run_cmd_with_timeout(&mut cmd, Duration::from_secs(1));
        assert!(res.is_err());
        assert!(t0.elapsed() < Duration::from_secs(5));
    }
}
