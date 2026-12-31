//! Pass the text through pipes, so that it never reaches the disk.
use super::{MAX_OUTPUT, START, expired};
use anyhow::{Context, Result, ensure};
use std::{
    io::{self, Read, Write},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

pub fn run(mut command: Command, prompt: &str, timeout: Duration) -> Result<String> {
    let child = command
        .args(["--file", "/dev/stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context(START)?;
    collect(child, prompt.as_bytes(), timeout)
}

// wait_with_output reads to EOF before waitpid. A second writer (including
// a descendant) can keep that pipe open long after the direct child exits.
pub fn collect(mut child: Child, prompt: &[u8], timeout: Duration) -> Result<String> {
    let result = exchange(&mut child, prompt, timeout);
    if result.is_err() {
        // Child caches a collected status. Never signal an already reaped PID.
        let _ = child.kill();
        child.wait().context("翻訳プロセスの回収に失敗しました")?;
    }
    result
}

fn exchange(child: &mut Child, mut prompt: &[u8], timeout: Duration) -> Result<String> {
    use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
    let start = Instant::now();
    let input = child.stdin.take().context("missing translator stdin")?;
    let mut output = child.stdout.take().context("missing translator stdout")?;
    fcntl_setfl(&input, fcntl_getfl(&input)? | OFlags::NONBLOCK)?;
    fcntl_setfl(&output, fcntl_getfl(&output)? | OFlags::NONBLOCK)?;
    let mut bytes = Vec::new();
    let mut buffer = [0; 8192];
    let mut writer = Some(input);
    loop {
        let status = child.try_wait()?;
        if let Some(status) = status {
            ensure!(status.success(), "Hy-MT3 で翻訳できませんでした ({status})");
            ensure!(prompt.is_empty(), "翻訳原文を送信できませんでした");
        } else {
            ensure!(start.elapsed() < timeout, "{}", expired(timeout));
        }
        if let Some(pipe) = writer.as_mut() {
            if !prompt.is_empty() {
                match pipe.write(prompt) {
                    Ok(0) => return Err(io::Error::from(io::ErrorKind::WriteZero).into()),
                    Ok(n) => prompt = &prompt[n..],
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                        ) => {}
                    Err(e) => return Err(e.into()),
                }
            }
            if prompt.is_empty() {
                writer.take();
            }
        }
        // Drain bytes already buffered at exit, without waiting for another
        // writer to close. Hy-MT3 is capped at 8192 generated tokens.
        match output.read(&mut buffer) {
            Ok(0) => (),
            Ok(n) => {
                ensure!(bytes.len() + n <= MAX_OUTPUT, "翻訳結果が大きすぎます");
                bytes.extend_from_slice(&buffer[..n]);
                continue;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
            Err(e) => return Err(e.into()),
        }
        if status.is_some() {
            return Ok(String::from_utf8(bytes)?);
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}
