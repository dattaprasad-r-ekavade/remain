use clap::Parser;
use remain::fetch::{fetch_all, parse_only};
use remain::model::{ProviderId, ProviderReport};
use serde::Serialize;
use std::io::{self, Write};
use std::process::ExitCode;

#[derive(Parser, Debug)]
#[command(
    name = "remain",
    about = "Show leftover AI subscription quota (Codex, Claude, Antigravity, Cursor, Grok)"
)]
struct Cli {
    /// Open the tray popup instead of printing a table
    #[arg(long)]
    gui: bool,
    /// Print JSON instead of a table
    #[arg(long)]
    json: bool,
    /// Comma-separated providers: codex,claude,agy,cursor,grok (default: all)
    #[arg(long, value_delimiter = ',')]
    only: Vec<String>,
}

#[derive(Serialize)]
struct JsonOut {
    ok: Vec<ProviderReport>,
    errors: Vec<JsonErr>,
}

#[derive(Serialize)]
struct JsonErr {
    provider: String,
    message: String,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let wanted = match parse_only(&cli.only) {
        Ok(v) => v,
        Err(msg) => {
            eprintln!("{msg}");
            return ExitCode::from(2);
        }
    };

    if cli.gui {
        if let Err(e) = remain::gui::run(wanted) {
            eprintln!("{e}");
            return ExitCode::from(1);
        }
        return ExitCode::SUCCESS;
    }

    let (ok, errors) = fetch_all(&wanted);

    if cli.json {
        let out = JsonOut {
            ok,
            errors: errors
                .into_iter()
                .map(|(id, message)| JsonErr {
                    provider: id.as_str().to_string(),
                    message,
                })
                .collect(),
        };
        match serde_json::to_string_pretty(&out) {
            Ok(s) => println!("{s}"),
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::from(1);
            }
        }
        return if out.errors.is_empty() {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(1)
        };
    }

    print_table(&ok, &errors);
    if errors.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn print_table(ok: &[ProviderReport], errors: &[(ProviderId, String)]) {
    let mut stdout = io::stdout().lock();
    let _ = writeln!(
        stdout,
        "{:<14} {:<12} {:>6} {:>6} {:>8}  {}",
        "SOURCE", "WINDOW", "USED", "LEFT", "PACE", "RESETS"
    );
    for report in ok {
        let plan = report
            .plan
            .as_deref()
            .map(|p| format!(" ({p})"))
            .unwrap_or_default();
        if report.windows.is_empty() {
            let _ = writeln!(
                stdout,
                "{:<14} {:<12} {:>6} {:>6} {:>8}  {}",
                report.id.as_str(),
                "—",
                "—",
                "—",
                "—",
                report.notes.join("; ")
            );
            continue;
        }
        for (i, w) in report.windows.iter().enumerate() {
            let src = if i == 0 {
                format!("{}{plan}", report.id.as_str())
            } else {
                String::new()
            };
            let used = format!("{:.0}%", w.used_percent);
            let left = format!("{:.0}%", w.left_percent());
            let pace = w
                .pace_label_at(chrono::Utc::now())
                .unwrap_or_else(|| "—".into());
            let _ = writeln!(
                stdout,
                "{:<14} {:<12} {:>6} {:>6} {:>8}  {}",
                src,
                w.name,
                used,
                left,
                pace,
                w.resets_local()
            );
        }
        if !report.notes.is_empty() {
            let _ = writeln!(stdout, "         {}", report.notes.join("; "));
        }
    }
    for (id, msg) in errors {
        let _ = writeln!(stdout, "{:<14} ERROR  {msg}", id.as_str());
    }
}
