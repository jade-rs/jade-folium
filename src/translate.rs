use anyhow::{Context, Result, ensure};
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

pub fn translate(text: &str, english: bool) -> Result<String> {
    let text = text.trim();
    ensure!(!text.is_empty(), "翻訳するテキストがありません");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("translation");
    let model = root.join("Hy-MT3-1.8B-Q4_K_M.gguf");
    ensure!(model.is_file(), "translation/setup.sh を実行してください");

    let language = if english { "English" } else { "Japanese" };
    let prompt = format!(
        "Translate the following text into {language}. Note that you should only output the translated result without any additional explanation:\n\n{text}"
    );
    let mut child = Command::new(root.join("llama-completion"))
        .env_clear()
        .arg("--model")
        .arg(model)
        .args(["--file", "/dev/stdin", "--no-escape"])
        .args(["--jinja", "--single-turn", "--no-display-prompt"])
        .args(["--offline", "--no-warmup"])
        .args(["--temp", "0", "--ctx-size", "16384", "--predict", "8192"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("翻訳環境を確認してください。translation/setup.sh を実行してください")?;
    let sent = child.stdin.take().unwrap().write_all(prompt.as_bytes());
    let output = child.wait_with_output()?;
    ensure!(output.status.success(), "Hy-MT3 で翻訳できませんでした");
    sent?;
    let result = String::from_utf8(output.stdout)?;
    let translation = result
        .trim_end()
        .strip_suffix(" [end of text]")
        .context("翻訳が途中で終了しました")?
        .trim();
    ensure!(!translation.is_empty(), "翻訳結果が空です");
    Ok(translation.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_blank_page() {
        assert!(translate("  \n", true).is_err());
    }

    #[test]
    #[ignore = "requires translation/setup.sh"]
    fn translates_both_directions() -> Result<()> {
        let english = translate("契約金額は120,000円です。", true)?;
        assert!(english.to_lowercase().contains("contract") && english.contains("120,000"));
        assert!(!english.contains("契約") && !english.contains("[end of text]"));
        let japanese = translate("The contract amount is 120,000 yen.", false)?;
        assert!(japanese.contains("契約") && japanese.contains("円"));
        assert!(!japanese.contains("contract"));
        Ok(())
    }
}
