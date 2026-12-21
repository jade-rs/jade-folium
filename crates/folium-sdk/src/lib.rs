//! Local, replayable PDF jobs. The operator provisions two disjoint directories
//! and grants only Folium write access to the output tree.
use anyhow::{Context, Result, ensure};
use folium::{
    Book,
    batch::{Outcome, Task},
    files,
    pdf::Document,
};
use rustix::fs::{Mode, OFlags, openat};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Operation {
    Inspect,
    Ocr,
    En,
    Ja,
    #[serde(rename = "en-compact")]
    EnCompact,
    #[serde(rename = "ja-compact")]
    JaCompact,
}

impl From<Operation> for Task {
    fn from(op: Operation) -> Self {
        match op {
            Operation::Inspect => Self::Inspect,
            Operation::Ocr => Self::Ocr,
            Operation::En => Self::English,
            Operation::Ja => Self::Japanese,
            Operation::EnCompact => Self::EnglishCompact,
            Operation::JaCompact => Self::JapaneseCompact,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub id: String,
    pub operation: Operation,
    pub input: String,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Report {
    pub id: String,
    #[serde(flatten)]
    pub outcome: Outcome,
    /// Relative to the job directory. No source paths or extracted text.
    pub artifact: Option<PathBuf>,
}

#[derive(Serialize, Deserialize)]
struct Receipt {
    request_digest: String,
    artifact_digest: Option<String>,
    report: Report,
}

pub struct Workspace {
    input: File,
    output: PathBuf,
    output_handle: File,
}

fn open_under(root: &File, name: &str) -> Result<File> {
    let mut file = root.try_clone()?;
    let mut parts = name.split('/').peekable();
    while let Some(part) = parts.next() {
        ensure!(!matches!(part, "" | "." | ".."), "invalid path");
        let mut flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
        if parts.peek().is_some() {
            flags |= OFlags::DIRECTORY;
        }
        file = openat(&file, part, flags, Mode::empty())?.into();
    }
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && meta.nlink() == 1,
        "expected a regular file with one link"
    );
    Ok(file)
}

fn artifact_digest(dir: &Path, artifact: Option<&Path>) -> Result<Option<String>> {
    artifact
        .map(|path| {
            let mut file = open_under(
                &File::open(dir)?,
                path.to_str().context("invalid artifact")?,
            )?;
            let mut hash = Sha256::new();
            io::copy(&mut file, &mut hash)?;
            Ok(format!("{:x}", hash.finalize()))
        })
        .transpose()
}

impl Workspace {
    pub fn new(input_root: &Path, output_root: &Path) -> Result<Self> {
        let input = input_root.canonicalize()?;
        let output = output_root.canonicalize()?;
        ensure!(input.is_dir() && output.is_dir(), "expected directories");
        for (root, other) in [(&input, &output), (&output, &input)] {
            let meta = root.metadata()?;
            for ancestor in other.ancestors() {
                let parent = ancestor.metadata()?;
                ensure!(
                    (meta.dev(), meta.ino()) != (parent.dev(), parent.ino()),
                    "overlapping roots"
                );
            }
        }
        Ok(Self {
            input: File::open(input)?,
            output_handle: File::open(&output)?,
            output,
        })
    }

    /// Serialize jobs across processes sharing this output root. Replaying a
    /// completed request checks the source and artifact before returning.
    pub fn execute(&self, request: &Request) -> Result<Report> {
        let id = &request.id;
        ensure!(
            (1..=64).contains(&id.len())
                && id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')),
            "invalid id"
        );
        ensure!(
            Path::new(&request.input)
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("pdf")),
            "expected PDF"
        );
        let lock = File::open(&self.output)?;
        let expected = self.output_handle.metadata()?;
        let actual = lock.metadata()?;
        ensure!(
            (expected.dev(), expected.ino()) == (actual.dev(), actual.ino()),
            "output root changed"
        );
        lock.lock()?;
        let bytes = Document::read_source(open_under(&self.input, &request.input)?)?;
        let digest = Sha256::new()
            .chain_update(serde_json::to_vec(request)?)
            .chain_update(&bytes)
            .finalize();
        let request_digest = format!("{digest:x}");
        let task = Task::from(request.operation);
        let name = Path::new("source.pdf");
        let artifact = files::output_name(name, task, 0);
        let job = self.output.join(id);
        match job.symlink_metadata() {
            Ok(meta) => {
                ensure!(meta.is_dir(), "invalid job directory");
                let file = open_under(&File::open(&job)?, "receipt.json")?;
                let saved: Receipt = serde_json::from_reader(file.take(16384))?;
                ensure!(
                    saved.request_digest == request_digest
                        && saved.report.id == *id
                        && saved.report.artifact == artifact,
                    "job id conflict"
                );
                ensure!(
                    saved.artifact_digest == artifact_digest(&job, artifact.as_deref())?,
                    "artifact changed"
                );
                return Ok(saved.report);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
        let document = Document::from_bytes(name.to_owned(), bytes)?;
        let staging = tempfile::tempdir_in(&self.output)?;
        let outcome = files::process_book(
            Book::from_document(document, Default::default()),
            task,
            0,
            Some(staging.path()),
        )?;
        let receipt = Receipt {
            request_digest,
            artifact_digest: artifact_digest(staging.path(), artifact.as_deref())?,
            report: Report {
                id: id.clone(),
                outcome,
                artifact,
            },
        };
        fs::write(
            staging.path().join("receipt.json"),
            serde_json::to_vec(&receipt)?,
        )?;
        fs::rename(staging.path(), job)?;
        Ok(receipt.report)
    }
}
