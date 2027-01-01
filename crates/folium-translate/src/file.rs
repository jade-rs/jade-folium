//! Pass the text through temporary files, for Windows, where a pipe cannot be read without
//! waiting and has no name to open. The files are the user's own and are removed afterwards.
use super::{MAX_OUTPUT, START, expired};
use anyhow::{Context, Result, bail, ensure};
use std::{
    io::{Read, Seek, Write},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub fn run(mut command: Command, prompt: &str, timeout: Duration) -> Result<String> {
    let mut input = tempfile::NamedTempFile::new()?;
    input.write_all(prompt.as_bytes())?;
    let mut output = tempfile::tempfile()?;
    let mut child = command
        .arg("--file")
        .arg(input.path())
        .stdin(Stdio::null())
        .stdout(output.try_clone()?)
        .stderr(Stdio::null())
        .spawn()
        .context(START)?;
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() < timeout => std::thread::sleep(Duration::from_millis(25)),
            result => {
                let _ = child.kill();
                child.wait().context("翻訳プロセスの回収に失敗しました")?;
                result?;
                bail!("{}", expired(timeout));
            }
        }
    };
    ensure!(status.success(), "Hy-MT3 で翻訳できませんでした ({status})");
    output.rewind()?;
    let mut text = String::new();
    output
        .take(MAX_OUTPUT as u64 + 1)
        .read_to_string(&mut text)?;
    ensure!(text.len() <= MAX_OUTPUT, "翻訳結果が大きすぎます");
    Ok(text)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn shell(script: &str) -> Command {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script, "sh"]);
        command
    }

    #[test]
    fn text_goes_in_and_out_through_files() -> Result<()> {
        let prompt = "契約\n".repeat(20_000);
        let long = Duration::from_secs(30);
        assert_eq!(run(shell("cat \"$2\""), &prompt, long)?, prompt);
        let error = run(shell("printf partial; exit 23"), "a", long).unwrap_err();
        assert!(error.to_string().contains("23"));
        let short = Duration::from_millis(50);
        let error = run(shell("printf partial; exec sleep 10"), "a", short).unwrap_err();
        assert!(error.to_string().contains("制限時間"));
        Ok(())
    }
}
