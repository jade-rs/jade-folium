use super::{pipe::collect, *};
use std::{
    io,
    os::fd::OwnedFd,
    process::{Child, ChildStdout, Command, Stdio},
    sync::mpsc,
    thread,
};

fn spawn(command: &str) -> Result<Child> {
    Ok(Command::new("/bin/sh")
        .args(["-c", command])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?)
}

fn reaped(pid: u32) {
    // SAFETY: only query the specific test child, without a status pointer.
    let rc = unsafe { libc::waitpid(pid as libc::pid_t, std::ptr::null_mut(), libc::WNOHANG) };
    let error = io::Error::last_os_error();
    assert_eq!(rc, -1);
    assert_eq!(error.raw_os_error(), Some(libc::ECHILD));
}

#[test]
fn fortieth_child_is_reaped_even_if_another_writer_is_open() -> Result<()> {
    for _ in 1..40 {
        let child = spawn("printf ok")?;
        let pid = child.id();
        assert_eq!(collect(child, b"", Duration::from_secs(30))?, "ok");
        reaped(pid);
    }

    // Retain a duplicate just like a subprocess inheriting the output pipe.
    // Release after the assertion or on timeout so regressions cannot hang CI.
    let (reader, writer) = io::pipe()?;
    let mut child = Command::new("/bin/sh")
        .args(["-c", "printf partial; exit 23"])
        .stdin(Stdio::piped())
        .stdout(writer.try_clone()?)
        .spawn()?;
    child.stdout = Some(ChildStdout::from(OwnedFd::from(reader)));
    let pid = child.id();
    let (release, hold) = mpsc::channel();
    let guard = thread::spawn(move || {
        let result = hold.recv_timeout(Duration::from_secs(20));
        drop(writer);
        result
    });
    let error = collect(child, b"", Duration::from_secs(30)).unwrap_err();
    reaped(pid);
    release.send(())?;
    guard.join().unwrap()?;
    assert!(error.to_string().contains("23"));
    assert!(!error.to_string().contains("partial"));
    let next = spawn("printf recovered")?;
    assert_eq!(collect(next, b"", Duration::from_secs(30))?, "recovered");
    Ok(())
}

#[test]
fn drains_large_duplex_pipes_and_handles_early_exit() -> Result<()> {
    let prompt = "a".repeat(256 * 1024);
    let child = spawn("exec /bin/cat")?;
    let pid = child.id();
    assert_eq!(
        collect(child, prompt.as_bytes(), Duration::from_secs(30))?,
        prompt
    );
    reaped(pid);

    for command in ["kill -TERM $$", "exec /usr/bin/yes"] {
        let child = spawn(command)?;
        let pid = child.id();
        assert!(collect(child, prompt.as_bytes(), Duration::from_secs(30)).is_err());
        reaped(pid);
    }
    Ok(())
}

#[test]
fn expired_inference_is_reaped_and_partial_output_discarded() -> Result<()> {
    let translator = Translator::new(".")
        .with_timeout(Duration::from_millis(50))
        .with_model(TranslationModel::Compact);
    let child = spawn("printf partial; exec /bin/sleep 10")?;
    let pid = child.id();
    let error = collect(child, b"", translator.timeout).unwrap_err();
    assert!(error.to_string().contains("制限時間"));
    assert!(!error.to_string().contains("partial"));
    reaped(pid);
    assert_eq!(
        collect(spawn("printf recovered")?, b"", Duration::from_secs(5))?,
        "recovered"
    );
    Ok(())
}
