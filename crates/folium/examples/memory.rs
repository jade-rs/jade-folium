//! Run via scripts/memory.py on macOS.
use anyhow::{Result, ensure};
use folium::{
    batch::{Checkpoint, Outcome, Queue, Task},
    files::process_file,
};
use std::{io, mem::MaybeUninit, path::PathBuf};

fn peak_bytes(who: libc::c_int) -> io::Result<libc::c_long> {
    let mut stats = MaybeUninit::<libc::rusage>::uninit();
    // SAFETY: getrusage fills the supplied struct on success.
    if unsafe { libc::getrusage(who, stats.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call above succeeded. Darwin reports ru_maxrss in bytes.
    Ok(unsafe { stats.assume_init() }.ru_maxrss)
}

fn main() -> Result<()> {
    let files: Vec<_> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let count = files.len();
    ensure!(count > 0, "Pass copies of the sample PDF");
    let mut queue = Queue::new(Task::Inspect, files);
    let temporary = tempfile::tempdir()?;
    let checkpoint = Checkpoint::open(temporary.path())?;
    checkpoint.save(&queue, None)?;
    while let Some(path) = queue.pending() {
        let result = process_file(path, queue.task(), queue.results().len(), None)?;
        ensure!(
            result
                == Outcome::Inspected {
                    pages: 2,
                    emails: 2,
                    empty_pages: 0
                },
            "Unexpected inspection result: {result:?}"
        );
        queue.record(result);
        checkpoint.save(&queue, None)?;
    }
    ensure!(queue.results().len() == count);
    ensure!(checkpoint.load()?.is_none());
    println!(
        "{} {} {}",
        count,
        peak_bytes(libc::RUSAGE_SELF)?,
        peak_bytes(libc::RUSAGE_CHILDREN)?
    );
    Ok(())
}
