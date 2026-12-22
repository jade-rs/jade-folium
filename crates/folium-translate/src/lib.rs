use anyhow::{Context, Result, ensure};
use folium_layout::Line;
use std::{
    io::{self, Read, Write},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    English,
    Japanese,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TranslationModel {
    #[default]
    Standard,
    Compact,
}

impl TranslationModel {
    fn filename(self) -> &'static str {
        match self {
            Self::Standard => "Hy-MT3-1.8B-Q4_K_M.gguf",
            Self::Compact => "Hy-MT3-1.8B.i1-IQ3_XS.gguf",
        }
    }
}

// Only the startup data volume is eligible. Unknown and removable mounts
// always use eager loading to avoid faults after device removal.
fn load_mode(path: &Path) -> &'static str {
    if let (Ok(data), Ok(file)) = (std::fs::metadata("/System/Volumes/Data"), path.metadata())
        && data.dev() == file.dev()
    {
        "mmap"
    } else {
        "none"
    }
}

pub struct Translator {
    model: TranslationModel,
    root: PathBuf,
    timeout: Duration,
}

impl Default for Translator {
    fn default() -> Self {
        if option_env!("FOLIUM_DISTRIBUTION").is_some() {
            return Self::new("/Library/Application Support/Folium/translation");
        }
        Self::new(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../translation"))
    }
}

impl Translator {
    /// Use a directory containing llama-completion and the Hy-MT3 model.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            model: TranslationModel::Standard,
            timeout: Duration::from_secs(600),
        }
    }

    /// Limit each inference subprocess, including separate retries. Defaults to ten minutes.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn model(&self) -> TranslationModel {
        self.model
    }

    pub fn with_model(&self, model: TranslationModel) -> Self {
        Self {
            root: self.root.clone(),
            model,
            timeout: self.timeout,
        }
    }

    /// Translate a page while keeping its original line order and bounds.
    pub fn translate_lines(&self, lines: &[Line], target: Language) -> Result<Vec<Line>> {
        if lines.iter().all(|line| line.text.trim().is_empty()) {
            return Ok(Vec::new());
        }
        let mut output = lines.to_vec();
        let mut pending: Vec<_> = output
            .iter_mut()
            .filter(|line| {
                line.text.split_whitespace().any(|word| {
                    word.chars().any(char::is_alphabetic)
                        && !word.contains('@')
                        && !word.contains("://")
                        && !word.starts_with("www.")
                })
            })
            .collect();
        for batch in pending.chunks_mut(32) {
            self.translate_batch(batch, target)?;
        }
        Ok(output)
    }

    fn translate_batch(&self, lines: &mut [&mut Line], target: Language) -> Result<()> {
        if let [line] = lines {
            line.text = self.translate(&line.text, target)?;
            return Ok(());
        }

        let input = lines
            .iter()
            .enumerate()
            .map(|(i, line)| format!("[{}] {}", i + 1, line.text.trim()))
            .collect::<Vec<_>>()
            .join("\n");
        let budget = match self.model {
            TranslationModel::Standard => 8192,
            TranslationModel::Compact => 1700,
        };
        if input.len() <= budget {
            let result = self.translate(&input, target)?;
            let translated: Option<Vec<_>> = result
                .lines()
                .filter(|s| !s.trim().is_empty())
                .enumerate()
                .map(|(i, s)| {
                    s.trim()
                        .strip_prefix(&format!("[{}]", i + 1))
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                })
                .collect();
            if let Some(texts) = translated
                && texts.len() == lines.len()
            {
                for (line, text) in lines.iter_mut().zip(texts) {
                    line.text = text.to_owned();
                }
                return Ok(());
            }
        }

        // Retry smaller groups if the model merged, dropped or reordered lines.
        let (left, right) = lines.split_at_mut(lines.len() / 2);
        self.translate_batch(left, target)?;
        self.translate_batch(right, target)
    }

    pub fn translate(&self, text: &str, target: Language) -> Result<String> {
        let text = text.trim();
        ensure!(!text.is_empty(), "翻訳するテキストがありません");
        let model = self
            .root
            .join(self.model.filename())
            .canonicalize()
            .with_context(|| match self.model {
                TranslationModel::Standard => "translation/setup.sh を実行してください",
                TranslationModel::Compact => "translation/setup.sh compact を実行してください",
            })?;
        ensure!(model.is_file(), "翻訳モデルの配置を確認してください");

        let language = match target {
            Language::English => "English",
            Language::Japanese => "Japanese",
        };
        let prompt = format!(
            "Translate the following text into {language}. Note that you should only output the translated result without any additional explanation:\n\n{text}"
        );
        translate_with_retry(prompt.len(), |context| {
            self.complete(&model, &prompt, context)
        })
    }

    fn complete(&self, model: &Path, prompt: &str, context: usize) -> Result<String> {
        let mut command = Command::new(self.root.join("llama-completion"));
        if self.model == TranslationModel::Compact {
            // This pinned conversion declares EOS 3 instead of the official 120020.
            command.args(["--override-kv", "tokenizer.ggml.eos_token_id=int:120020"]);
        }
        // Stock llama.cpp ignores these. The optional Folium build sizes its
        // KV cache from the rendered prompt and keeps the full budget on retry.
        command.env_clear().env("FOLIUM_HY_MT3", "1");
        if context == initial_context(prompt.len()) && context < MAX_CONTEXT {
            command.env("FOLIUM_FIRST_PASS", "1");
        }
        let child = command
            .arg("--model")
            .arg(model)
            .args(["--file", "/dev/stdin", "--no-escape"])
            .args(["--jinja", "--single-turn", "--no-display-prompt"])
            .args(["--offline", "--no-warmup"])
            .args(["--load-mode", load_mode(model)])
            .args(["--temp", "0", "-b", "128", "-ub", "128"])
            .arg("--ctx-size")
            .arg(context.to_string())
            .arg("--predict")
            .arg((context / 2).to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("翻訳環境を確認してください。translation/setup.sh を実行してください")?;
        collect(child, prompt.as_bytes(), self.timeout)
    }
}

// wait_with_output reads to EOF before waitpid. A second writer (including
// a descendant) can keep that pipe open long after the direct child exits.
fn collect(mut child: Child, prompt: &[u8], timeout: Duration) -> Result<String> {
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
            ensure!(
                start.elapsed() < timeout,
                "翻訳が制限時間（{} 秒）を超えました。",
                timeout.as_secs_f64()
            );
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
                ensure!(bytes.len() + n <= 1024 * 1024, "翻訳結果が大きすぎます");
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

const MAX_CONTEXT: usize = 16384;

fn translate_with_retry(
    bytes: usize,
    mut complete: impl FnMut(usize) -> Result<String>,
) -> Result<String> {
    // Reserve half for generation, allowing a byte per token plus template overhead.
    let mut context = initial_context(bytes);
    loop {
        let result = complete(context)?;
        if let Some(translation) = result.trim_end().strip_suffix(" [end of text]") {
            let translation = translation.trim();
            ensure!(!translation.is_empty(), "翻訳結果が空です");
            return Ok(translation.to_owned());
        }
        ensure!(context < MAX_CONTEXT, "翻訳が途中で終了しました");
        context *= 2;
    }
}

fn initial_context(bytes: usize) -> usize {
    ((bytes.min(8192) + 128) * 2)
        .next_power_of_two()
        .clamp(1024, MAX_CONTEXT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_scales_with_prompt_and_stays_bounded() {
        assert_eq!(initial_context(384), 1024);
        assert_eq!(initial_context(385), 2048);
        assert_eq!(initial_context(1800), 4096);
        assert_eq!(initial_context(usize::MAX), MAX_CONTEXT);
    }

    #[test]
    fn incomplete_generation_retries_within_original_budget() -> Result<()> {
        let mut contexts = Vec::new();
        let text = translate_with_retry(180, |ctx| {
            contexts.push(ctx);
            Ok(if ctx == 1024 {
                "partial"
            } else {
                "complete [end of text]\n"
            }
            .into())
        })?;
        assert_eq!(contexts, [1024, 2048]);
        assert_eq!(text, "complete");
        contexts.clear();
        assert!(
            translate_with_retry(180, |ctx| {
                contexts.push(ctx);
                Ok("partial".into())
            })
            .is_err()
        );
        assert_eq!(contexts, [1024, 2048, 4096, 8192, 16384]);
        Ok(())
    }

    fn page(text: &str) -> Vec<Line> {
        text.lines()
            .enumerate()
            .map(|(i, s)| Line {
                text: s.to_owned(),
                bounds: [[10., 800. - 20. * i as f32], [100., 16.]],
            })
            .collect()
    }

    #[test]
    fn blank_pages_and_identifiers_need_no_model() -> Result<()> {
        let translator = Translator::new("missing");
        assert!(translator.translate("  \n", Language::English).is_err());
        assert!(
            translator
                .translate_lines(&page(" \n "), Language::Japanese)?
                .is_empty()
        );
        let lines = page("contact@example.com\nhttps://example.com/test\n120,000");
        assert_eq!(
            translator.translate_lines(&lines, Language::Japanese)?,
            lines
        );
        Ok(())
    }

    #[test]
    #[ignore = "requires translation/setup.sh"]
    fn translates_both_directions_and_preserves_layout() -> Result<()> {
        let translator = Translator::default();
        let lines = page(
            "業務委託契約書\n会社名：株式会社青葉\n契約締結日：2026 年12月20日\n契約金額：120,000円\ncontact@example.com",
        );
        let english = translator.translate_lines(&lines, Language::English)?;
        assert_eq!(english.len(), lines.len());
        for (source, translated) in lines.iter().zip(&english) {
            assert_eq!(translated.bounds, source.bounds);
        }
        assert!(!english[0].text.contains("契約"));
        assert!(english[2].text.contains("2026"));
        assert!(english[3].text.to_lowercase().contains("contract"));
        assert!(english[3].text.contains("120,000"));
        assert_eq!(english[4], lines[4]);
        let japanese =
            translator.translate("The contract amount is 120,000 yen.", Language::Japanese)?;
        assert!(japanese.contains("契約") && japanese.contains("円"));
        assert!(!japanese.contains("contract"));
        Ok(())
    }
}

#[cfg(test)]
mod collection_tests;
