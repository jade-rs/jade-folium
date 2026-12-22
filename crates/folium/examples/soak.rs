//! Run with scripts/soak.py on macOS.
#[cfg(target_os = "macos")]
mod mac {
    use anyhow::{Result, ensure};
    use folium::{Book, Language::English, TranslationModel, pdf::Document};
    use std::{
        path::Path,
        process::{Command, id},
        time::Instant,
    };

    fn check(path: &Path, model: TranslationModel) -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut book = if option_env!("FOLIUM_DISTRIBUTION").is_some() {
            let root = std::env::current_exe()?.parent().unwrap().to_owned();
            Book::with_engines(
                path,
                folium::Engines {
                    ocr: folium::ocr::Ocr::new(root.join("ocr")),
                    translator: folium::translate::Translator::new(root.join("translation")),
                    ..Default::default()
                },
            )?
        } else {
            Book::open(path)?
        };
        book.set_translation_model(model);
        ensure!(book.document().source.len() > 10 * 1024 * 1024);
        ensure!(
            book.pages().len() == 2
                && book
                    .document()
                    .index
                    .texts
                    .iter()
                    .all(|t| t.trim().is_empty())
        );
        book.ocr_all()?;
        for (p, marker) in ["120,000", "2027"].iter().enumerate() {
            let source = book.text(p).unwrap();
            ensure!(source.contains(marker) && !source.is_ascii());
        }
        book.translate_all(English)?;
        let out = dir.path().join("out.pdf");
        book.save_translation(&out, English)?;
        let result = Document::open(out)?;
        ensure!(result.index.sizes == book.document().index.sizes);
        for (p, marker) in ["120,000", "2027"].iter().enumerate() {
            let text = &result.index.texts[p];
            ensure!(
                text.contains(marker)
                    && text.chars().filter(char::is_ascii_alphabetic).count() >= 4
            );
            let original = book.pages()[p].ocr_lines().unwrap();
            let translated = book.pages()[p].translated_lines(English).unwrap();
            ensure!(
                original
                    .iter()
                    .map(|l| l.bounds)
                    .eq(translated.iter().map(|l| l.bounds))
            );
        }
        Ok(())
    }

    fn footprint() -> Result<u64> {
        let mut info = std::mem::MaybeUninit::<libc::rusage_info_v2>::uninit();
        // SAFETY: the flavor and the output buffer have matching Darwin ABI.
        let rc = unsafe {
            libc::proc_pid_rusage(
                id() as libc::pid_t,
                libc::RUSAGE_INFO_V2,
                info.as_mut_ptr().cast(),
            )
        };
        if rc != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        // SAFETY: proc_pid_rusage initialized v2 on success.
        Ok(unsafe { info.assume_init() }.ri_phys_footprint)
    }

    pub fn run() -> Result<()> {
        let args: Vec<_> = std::env::args().collect();
        ensure!((4..=6).contains(&args.len()));
        let model = match args.get(4).map(String::as_str) {
            None | Some("standard") => TranslationModel::Standard,
            Some("compact") => TranslationModel::Compact,
            _ => anyhow::bail!("unknown translation model"),
        };
        let minimum = args
            .get(5)
            .map(|n| n.parse::<usize>())
            .transpose()?
            .unwrap_or(1);
        let source_len = usize::try_from(std::fs::metadata(&args[1])?.len())?;
        let secs = args[2].parse::<u64>()?;
        let start = Instant::now();
        println!("pid={}", id());
        for i in 1.. {
            check(Path::new(&args[1]), model)?;
            folium::files::release_batch_memory(source_len);
            let mut stats = std::mem::MaybeUninit::<libc::malloc_statistics_t>::uninit();
            // SAFETY: null denotes all zones. Darwin fills the statistics struct.
            let stats = unsafe {
                libc::malloc_zone_statistics(std::ptr::null_mut(), stats.as_mut_ptr());
                stats.assume_init()
            };
            let physical = footprint()?;
            let output = Command::new("ps")
                .args(["-o", "rss=", "-p", &id().to_string()])
                .output()?;
            let rss = std::str::from_utf8(&output.stdout)?.trim().parse::<u64>()?;
            let deadline = Instant::now() + std::time::Duration::from_secs(2);
            loop {
                let mut status = 0;
                // SAFETY: status is writable and this standalone worker owns its children.
                let pid = unsafe { libc::waitpid(-1, &mut status, libc::WNOHANG) };
                let errno = (pid < 0)
                    .then(|| std::io::Error::last_os_error().raw_os_error())
                    .flatten();
                if errno == Some(libc::ECHILD) {
                    break;
                }
                eprintln!("iteration={i} waitpid={pid} status={status} errno={errno:?}");
                ensure!(pid <= 0, "unexpected unreaped process {pid}");
                ensure!(
                    pid == 0 || errno == Some(libc::EINTR),
                    "waitpid error {errno:?}"
                );
                ensure!(Instant::now() < deadline, "child still running");
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            println!(
                "{i},{:.3},{rss},{},{},{physical}",
                start.elapsed().as_secs_f64(),
                stats.size_in_use,
                stats.size_allocated
            );
            if (i >= minimum && start.elapsed().as_secs() >= secs) || Path::new(&args[3]).exists() {
                break;
            }
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
fn main() -> anyhow::Result<()> {
    mac::run()
}

#[cfg(not(target_os = "macos"))]
fn main() {
    panic!("macOS only")
}
