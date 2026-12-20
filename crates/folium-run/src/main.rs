use folium_sdk::Workspace;
use std::{io, path::PathBuf, process::ExitCode};

fn main() -> ExitCode {
    let roots = std::env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .collect::<Vec<_>>();
    if roots.len() != 2 || !roots.iter().all(|path| path.is_absolute()) {
        eprintln!("folium-run 入力ディレクトリの絶対パス 出力ディレクトリの絶対パス");
        return ExitCode::from(2);
    }
    let Ok(workspace) = Workspace::new(&roots[0], &roots[1]) else {
        eprintln!("入出力ディレクトリを確認してください");
        return ExitCode::from(2);
    };
    match folium_run::run(&workspace, io::stdin().lock(), io::stdout().lock()) {
        Ok(summary) if summary.failed == 0 => ExitCode::SUCCESS,
        Ok(_) => ExitCode::FAILURE,
        Err(_) => {
            eprintln!("入出力が中断されました");
            ExitCode::from(2)
        }
    }
}
